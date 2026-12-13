//! Automatic reconnect after the server dropped a connection (idle timeout, restart, network).
//!
//! The tab remembers server and folder, waits a little and connects again, up to
//! [`RECONNECT_DELAYS`]`.len()` times. On success it opens the same folder again; transfers that
//! were interrupted are still queued and continue from where they stopped. A wrong password or
//! a changed host key ends the attempts: those need the user.

use super::*;

/// Seconds to wait before each attempt.
pub const RECONNECT_DELAYS: [f64; 5] = [2.0, 5.0, 15.0, 30.0, 60.0];

/// What a tab needs to connect again after losing its connection.
#[derive(Clone, Debug)]
pub struct Reconnect {
    pub site: Site,
    /// Server folder the tab showed.
    pub dir: VPath,
    /// Attempts already made.
    pub attempt: usize,
    /// When ([`Session::now`]) the next attempt starts; `None` after the last one failed
    /// (kept so Ctrl+R still knows server and folder).
    pub at: Option<f64>,
}

impl Reconnect {
    /// Seconds until the next attempt, if one is planned.
    pub fn wait(&self, now: f64) -> Option<f64> {
        self.at.map(|at| (at - now).max(0.0))
    }
}

/// Demo scene `reconnect`: the server dropped the connection, the second attempt is due in 12 s.
pub fn demo_lost(s: &mut Session) {
    s.on_lost("connection reset by peer");
    if let Some(r) = s.tab.reconnect.as_mut() {
        r.attempt = 1;
        r.at = Some(s.now + 12.0);
    }
}

impl Session {
    /// Plan attempt number `attempt` (0-based). False if all attempts are used up; then the
    /// server and folder stay remembered for a manual reconnect.
    pub(crate) fn schedule_reconnect(&mut self, site: Site, dir: VPath, attempt: usize) -> bool {
        let at = RECONNECT_DELAYS.get(attempt).map(|d| self.now + d);
        self.tab.reconnect = Some(Reconnect { site, dir, attempt, at });
        at.is_some()
    }

    /// The server closed the connection of the current tab while it was online.
    pub(crate) fn on_lost(&mut self, detail: &str) {
        let site = match &self.tab.conn {
            Conn::Online { site } => site.clone(),
            _ => return,
        };
        let dir = self.tab.remote.path.clone();
        if self.settings.auto_reconnect {
            let msg = trf(
                "The server closed the connection ({detail}). Reconnecting …",
                &[("detail", detail)],
            );
            self.log(LogKind::Error, msg.clone());
            self.events.push(Event::Notice { message: msg });
            self.drop_connection();
            self.schedule_reconnect(site, dir, 0);
        } else {
            let msg = trf(
                "The server closed the connection ({detail}). Reconnect with Ctrl+R.",
                &[("detail", detail)],
            );
            self.log(LogKind::Error, msg.clone());
            self.events.push(Event::Error { message: msg });
            self.drop_connection();
            // Remember server and folder for Ctrl+R, without trying on our own.
            self.schedule_reconnect(site, dir, RECONNECT_DELAYS.len());
        }
    }

    /// Start a planned attempt when its time has come (called for every tab from `tick`).
    pub(crate) fn poll_reconnect(&mut self) {
        let due = self
            .tab
            .reconnect
            .as_ref()
            .is_some_and(|r| r.at.is_some_and(|at| self.now >= at));
        if !due || !matches!(self.tab.conn, Conn::Off) {
            return;
        }
        let Some(r) = self.tab.reconnect.take() else { return };
        let n = (r.attempt + 1).to_string();
        let max = RECONNECT_DELAYS.len().to_string();
        self.log_from(
            LogKind::Info,
            trf("Reconnect attempt {n} of {max}", &[("n", &n), ("max", &max)]),
            r.site.name.clone(),
        );
        self.connect_again(r);
    }

    /// Connect to `r.site` again and open `r.dir` once connected. Questions (password, host
    /// key, vault) go to the user as usual and end the automatic attempts.
    pub(crate) fn connect_again(&mut self, r: Reconnect) {
        match crate::cmd::connect_site(self, r.site.clone(), &json!({}), "site.reconnect") {
            Ok(_) => match self.tab.connect_ctx.as_mut() {
                Some(ctx) => ctx.reconnect = Some(r),
                // Waiting for the user (password, vault); keep server and folder for Ctrl+R.
                None => self.tab.reconnect = Some(Reconnect { at: None, ..r }),
            },
            Err(e) => {
                self.log(LogKind::Error, e.0);
                self.reconnect_failed(r);
            }
        }
    }

    /// Connected to the server behind pool `key` (again): transfers that failed only because
    /// the connection was gone go back into the queue and continue where they stopped.
    pub(crate) fn resume_lost(&mut self, key: &str) {
        let mut n = 0;
        for t in &mut self.transfers {
            if self.lost_transfers.contains(&t.id)
                && t.pool_key.as_deref() == Some(key)
                && matches!(t.state, TState::Failed(_))
            {
                t.state = TState::Queued;
                t.resume = true;
                n += 1;
            }
        }
        // Forget what was resumed, retried by hand or removed in the meantime.
        let failed: BTreeSet<u64> = self
            .transfers
            .iter()
            .filter(|t| matches!(t.state, TState::Failed(_)))
            .map(|t| t.id)
            .collect();
        self.lost_transfers.retain(|id| failed.contains(id));
        if n > 0 {
            self.log(
                LogKind::Info,
                trf("Continuing {count} interrupted transfers", &[("count", &n.to_string())]),
            );
        }
    }

    /// An attempt failed on the network: plan the next one, or give up and say so.
    pub(crate) fn reconnect_failed(&mut self, r: Reconnect) {
        let next = r.attempt + 1;
        if self.schedule_reconnect(r.site.clone(), r.dir.clone(), next) {
            let secs = RECONNECT_DELAYS.get(next).copied().unwrap_or_default().to_string();
            self.log_from(
                LogKind::Info,
                trf("Trying again in {seconds} s", &[("seconds", &secs)]),
                r.site.name.clone(),
            );
        } else {
            let msg = trf(
                "Could not reconnect to {host}. Reconnect with Ctrl+R.",
                &[("host", &r.site.host)],
            );
            self.log_from(LogKind::Error, msg.clone(), r.site.name.clone());
            self.events.push(Event::Error { message: msg });
        }
    }
}
