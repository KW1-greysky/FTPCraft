//! Demo mode: fake servers, a fake local disk and simulated transfers. Used by
//! `ftpcraft --demo`, screenshots and tests. Real connections replace this from M3 on.

use ftpcraft_core::{AuthKind, Protocol, Site, VPath};
use ftpcraft_i18n::{tr, trf};
use ftpcraft_vfs::{MemNode as N, MemoryFs, Vfs};
use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;

use crate::{Conn, Direction, LogKind, Session, Side, TState};

/// Demo dates are given in local time, so the screenshots show them as written.
fn t(s: &str) -> Option<Timestamp> {
    let civil = DateTime::strptime("%d.%m.%Y %H:%M", s).ok()?;
    TimeZone::system().to_timestamp(civil).ok()
}

fn p(s: &str) -> VPath {
    VPath::parse(s).unwrap_or_default()
}

pub fn session() -> Session {
    let local = MemoryFs::new("demo", p("/home/user"), local_tree());
    let mut s = Session::with(Box::new(local), p("/home/user/projekte/kundenportal"), sites(), true);
    s.log(
        LogKind::Info,
        tr("FTPCraft started in demo mode (no real connections)").to_string(),
    );
    s
}

fn local_tree() -> Vec<N> {
    let site = N::dir(
        "kundenportal",
        t("27.11.2026 18:12"),
        vec![
            N::dir(
                "assets",
                t("27.11.2026 18:10"),
                vec![
                    N::file("app.css", 48_211, t("27.11.2026 18:10")),
                    N::file("app.js", 212_904, t("27.11.2026 18:10")),
                    N::file("logo.svg", 4_102, t("02.10.2026 09:44")),
                ],
            ),
            N::dir(
                "images",
                t("20.11.2026 11:02"),
                vec![
                    N::file("hero.webp", 381_220, t("20.11.2026 11:02")),
                    N::file("team.jpg", 1_204_331, t("14.09.2026 16:20")),
                ],
            ),
            N::file("index.html", 18_442, t("27.11.2026 18:12")),
            N::file("kontakt.html", 9_871, t("21.11.2026 10:05")),
            N::file(".htaccess", 1_204, t("03.06.2026 08:30")),
            N::file("robots.txt", 88, t("03.06.2026 08:30")),
            N::file("sitemap.xml", 3_410, t("27.11.2026 18:12")),
        ],
    );
    vec![N::dir(
        "home",
        None,
        vec![N::dir(
            "user",
            t("28.11.2026 09:00"),
            vec![
                N::dir(
                    "Downloads",
                    t("28.11.2026 08:41"),
                    vec![
                        N::file("rechnung-2026-11.pdf", 182_330, t("28.11.2026 08:41")),
                        N::file("backup-shop.zip", 84_120_331, t("26.11.2026 22:15")),
                    ],
                ),
                N::dir(
                    "Dokumente",
                    t("12.11.2026 14:03"),
                    vec![N::file("notizen.md", 2_301, t("12.11.2026 14:03"))],
                ),
                N::dir(
                    "projekte",
                    t("27.11.2026 18:12"),
                    vec![
                        site,
                        N::dir(
                            "shop-theme",
                            t("25.11.2026 13:40"),
                            vec![N::file("theme.zip", 5_830_112, t("25.11.2026 13:40"))],
                        ),
                    ],
                ),
                N::file(".bashrc", 3_771, t("28.11.2026 09:00")),
            ],
        )],
    )]
}

fn remote_fs() -> MemoryFs {
    let html = N::dir(
        "html",
        t("26.11.2026 07:55"),
        vec![
            N::dir(
                "assets",
                t("26.11.2026 07:55"),
                vec![
                    N::file("app.css", 47_980, t("26.11.2026 07:55")),
                    N::file("app.js", 210_114, t("26.11.2026 07:55")),
                    N::file("logo.svg", 4_102, t("02.10.2026 09:50")),
                ],
            ),
            N::dir(
                "images",
                t("14.09.2026 16:31"),
                vec![N::file("team.jpg", 1_204_331, t("14.09.2026 16:31"))],
            ),
            N::dir("cgi-bin", t("03.06.2026 08:30"), vec![]),
            N::file("index.html", 18_102, t("26.11.2026 07:55")),
            N::file("kontakt.html", 9_871, t("21.11.2026 10:09")),
            N::file(".htaccess", 1_204, t("03.06.2026 08:31")),
            N::file("favicon.ico", 15_086, t("03.06.2026 08:31")),
        ],
    );
    MemoryFs::new(
        "demo-server",
        p("/var/www/html"),
        vec![
            N::dir(
                "var",
                None,
                vec![N::dir(
                    "www",
                    t("26.11.2026 07:55"),
                    vec![
                        html,
                        N::dir(
                            "logs",
                            t("28.11.2026 06:00"),
                            vec![
                                N::file("access.log", 12_402_114, t("28.11.2026 06:00")),
                                N::file("error.log", 88_213, t("27.11.2026 23:41")),
                            ],
                        ),
                        N::file("backup.sql", 31_442_090, t("20.11.2026 03:00")),
                    ],
                )],
            ),
            N::dir("home", None, vec![]),
        ],
    )
}

fn sites() -> Vec<Site> {
    let s = |id, name: &str, group: &str, protocol: Protocol, host: &str, user: &str, auth, known| Site {
        id,
        name: name.into(),
        group: group.into(),
        protocol,
        host: host.into(),
        port: protocol.default_port(),
        user: user.into(),
        auth,
        key_file: if auth == AuthKind::KeyFile {
            "~/.ssh/id_ed25519".into()
        } else {
            String::new()
        },
        remote_dir: "/var/www/html".into(),
        local_dir: "/home/user/projekte/kundenportal".into(),
        host_key_known: known,
        pairs: Vec::new(),
    };
    vec![
        s(
            1,
            "Kundenportal Live",
            "Kunden",
            Protocol::Sftp,
            "portal.example.com",
            "deploy",
            AuthKind::KeyFile,
            true,
        ),
        s(
            2,
            "Kundenportal Staging",
            "Kunden",
            Protocol::Sftp,
            "staging.example.com",
            "deploy",
            AuthKind::KeyFile,
            false,
        ),
        s(
            3,
            "Bäckerei Webspace",
            "Kunden",
            Protocol::Ftps,
            "ftp.example.net",
            "web42",
            AuthKind::Password,
            true,
        ),
        s(
            4,
            "Shop Staging",
            "Eigene",
            Protocol::Sftp,
            "shop-staging.example.org",
            "ssh-user",
            AuthKind::Password,
            true,
        ),
        s(
            5,
            "NAS Zuhause",
            "Eigene",
            Protocol::Sftp,
            "nas.local",
            "user",
            AuthKind::Agent,
            true,
        ),
        s(
            6,
            "Alter Webspace",
            "Archiv",
            Protocol::Ftp,
            "ftp.old-hosting.example",
            "kunde123",
            AuthKind::AskEveryTime,
            true,
        ),
    ]
}

/// Deterministic fake host key fingerprint.
pub fn fingerprint(host: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in host.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::from("SHA256:");
    for i in 0..43u64 {
        h = h.rotate_left(7).wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(i);
        out.push(char::from(alphabet[(h % 64) as usize]));
    }
    out
}

pub(crate) fn finish_connect(s: &mut Session, site: Site) {
    let enc = match site.protocol {
        Protocol::Sftp => "SSH-2.0, aes256-gcm",
        Protocol::Ftps => "TLS 1.3",
        Protocol::Ftp => tr("unencrypted"),
    };
    s.log(LogKind::Reply, trf("Connected ({detail})", &[("detail", enc)]));
    if site.protocol == Protocol::Ftp {
        s.log(
            LogKind::Error,
            tr("Warning: FTP sends password and data in plain text").to_string(),
        );
    }
    s.log(LogKind::Command, format!("USER {}", site.user));
    s.log(LogKind::Reply, trf("Logged in as {user}", &[("user", &site.user)]));
    let fs = remote_fs();
    let start = match VPath::parse(&site.remote_dir) {
        Ok(p) if !site.remote_dir.trim().is_empty() => p,
        _ => fs.home(),
    };
    s.tab.remote_fs = Some(Box::new(fs));
    s.tab.remote = crate::Pane::new(start);
    if let Some(known) = s.sites.iter_mut().find(|x| x.id == site.id) {
        known.host_key_known = true;
    }
    s.tab.conn = Conn::Online { site };
    match s.reload(Side::Remote) {
        Ok(()) => {
            let n = s.tab.remote.listing.len().to_string();
            let p = s.tab.remote.path.to_string();
            s.log(LogKind::Command, format!("LIST {p}"));
            s.log(
                LogKind::Reply,
                trf("Directory listing received: {count} entries", &[("count", &n)]),
            );
        }
        Err(e) => s.log(LogKind::Error, e.0),
    }
}

/// Move running demo transfers forward; returns true while any runs.
pub(crate) fn advance_transfers(s: &mut Session, dt: f64) -> bool {
    // Demo transfers run while the tab they came from is connected.
    let online: Vec<u32> = s.tabs().iter().filter(|t| t.state == "online").map(|t| t.id).collect();
    let simulated = |t: &crate::Transfer| t.payload.is_some() && online.contains(&t.tab);
    let running = s.transfers.iter().filter(|t| t.state == TState::Running).count();
    let mut free = s.settings.parallel.saturating_sub(running);
    for (priority, i) in crate::Priority::passes(s.transfers.len()) {
        if free == 0 {
            break;
        }
        let Some(t) = s.transfers.get_mut(i) else { break };
        if t.state == TState::Queued && t.priority == priority && simulated(t) {
            t.state = TState::Running;
            free -= 1;
        }
    }
    let now = s.now;
    let mut busy = false;
    let mut finished = Vec::new();
    for t in &mut s.transfers {
        if t.state != TState::Running || !simulated(t) {
            continue;
        }
        busy = true;
        let jitter = 1.0 + 0.25 * ((now * 1.7 + t.id as f64).sin());
        t.speed = 2_400_000.0 * jitter;
        // Tiny files still take a moment, so progress is visible.
        let duration = (t.size as f64 / t.speed).max(2.5);
        t.done = (t.done + t.size as f64 / duration * dt).min(t.size as f64);
        if t.done >= t.size as f64 {
            t.state = TState::Done;
            finished.push(t.clone());
        }
    }
    for t in finished {
        let side = if t.direction == Direction::Upload {
            Side::Remote
        } else {
            Side::Local
        };
        // The upload lands in the server file system of the tab it came from.
        let back = s.tab.id;
        if s.enter_tab(t.tab) {
            if let Some(node) = t.payload.clone()
                && let Ok(fs) = s.fs_mut(side)
                && let Some(mem) = fs.as_memory_mut()
                && let Err(e) = mem.import(&t.to_dir, node)
            {
                s.log(LogKind::Error, e.to_string());
            }
            let key = if t.direction == Direction::Upload {
                "Uploaded: {name} ({size})"
            } else {
                "Downloaded: {name} ({size})"
            };
            let size = ftpcraft_i18n::fmt_size(t.size);
            s.log(LogKind::Reply, trf(key, &[("name", &t.name), ("size", &size)]));
            if side == Side::Remote && s.pane(side).path == t.to_dir {
                let _ = s.reload(side);
            }
            s.enter_tab(back);
        }
        if side == Side::Local {
            // The local disk is shared: every tab showing the folder sees the new file.
            s.reload_where(t.direction, &t.to_dir, None);
        }
    }
    busy
}

/// Put the demo into a named state (connected, queue filled, …) for screenshots and tests.
pub fn scene(s: &mut Session, name: &str) {
    if name == "empty" {
        return;
    }
    if let Some(site) = s.sites.first().cloned() {
        s.selected_site = Some(site.id);
        s.log(
            LogKind::Info,
            trf(
                "Connecting to {host}:{port} ({protocol}) …",
                &[
                    ("host", &site.host),
                    ("port", &site.port.to_string()),
                    ("protocol", site.protocol.label()),
                ],
            ),
        );
        finish_connect(s, site);
    }
    for n in ["index.html", "sitemap.xml"] {
        s.tab.local.selected.insert(n.to_string());
    }
    let local = s.tab.local.path.clone();
    let remote = s.tab.remote.path.clone();
    let add = |s: &mut Session, name: &str, frac: f64, state: TState| {
        let Some(node) = s.local_fs.as_memory_mut().and_then(|m| m.export(&local, name)) else {
            return;
        };
        let size = node.total_size().max(1);
        let id = s.next_id;
        s.next_id += 1;
        s.transfers.push(crate::Transfer {
            id,
            direction: Direction::Upload,
            name: name.into(),
            is_dir: node.entry.is_dir(),
            from: format!("{local}/{name}"),
            to: format!("{remote}/{name}"),
            to_dir: remote.clone(),
            size,
            done: size as f64 * frac,
            speed: 3_600_000.0,
            state,
            payload: Some(node),
            local_path: None,
            remote_path: None,
            resume: false,
            ctl: None,
            priority: crate::Priority::Normal,
            tab: s.tab.id,
            pool_key: None,
            chmod: None,
            edit: None,
            sync: None,
            delete: None,
        });
    };
    add(s, "images", 0.42, TState::Running);
    add(s, "sitemap.xml", 0.8, TState::Running);
    add(s, "robots.txt", 0.0, TState::Queued);
    add(s, "kontakt.html", 1.0, TState::Done);
    add(s, "index.html", 0.0, TState::Failed(tr("550 Permission denied").into()));
    s.queue_paused = name != "live";
    if matches!(name, "edits" | "editconflict") {
        crate::edit::demo_edits(s);
    }
    if name == "preview" {
        crate::preview::demo_preview(s);
    }
}
