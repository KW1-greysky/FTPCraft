//! Fake data for the clickdummy. Replaced by `crates/protocol` + `crates/vault` later.

#[derive(Clone, Debug)]
pub struct Node {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub modified: String,
    pub perms: String,
    pub children: Vec<Node>,
}

impl Node {
    pub fn dir(name: &str, modified: &str, children: Vec<Node>) -> Self {
        Self {
            name: name.into(),
            dir: true,
            size: 0,
            modified: modified.into(),
            perms: "drwxr-xr-x".into(),
            children,
        }
    }

    pub fn file(name: &str, size: u64, modified: &str) -> Self {
        Self {
            name: name.into(),
            dir: false,
            size,
            modified: modified.into(),
            perms: "-rw-r--r--".into(),
            children: Vec::new(),
        }
    }

    pub fn total_size(&self) -> u64 {
        if self.dir {
            self.children.iter().map(Node::total_size).sum()
        } else {
            self.size
        }
    }
}

/// A fake file system tree rooted at `/`.
#[derive(Clone, Debug)]
pub struct MockFs {
    pub root: Node,
}

impl MockFs {
    pub fn get(&self, path: &[String]) -> Option<&Node> {
        let mut n = &self.root;
        for seg in path {
            n = n.children.iter().find(|c| c.dir && &c.name == seg)?;
        }
        Some(n)
    }

    pub fn get_mut(&mut self, path: &[String]) -> Option<&mut Node> {
        let mut n = &mut self.root;
        for seg in path {
            n = n.children.iter_mut().find(|c| c.dir && &c.name == seg)?;
        }
        Some(n)
    }

    pub fn list(&self, path: &[String]) -> &[Node] {
        self.get(path).map(|n| n.children.as_slice()).unwrap_or(&[])
    }

    pub fn find(&self, path: &[String], name: &str) -> Option<&Node> {
        self.list(path).iter().find(|n| n.name == name)
    }

    pub fn insert(&mut self, path: &[String], node: Node) {
        if let Some(dir) = self.get_mut(path) {
            dir.children.retain(|c| c.name != node.name);
            dir.children.push(node);
        }
    }

    pub fn remove(&mut self, path: &[String], name: &str) {
        if let Some(dir) = self.get_mut(path) {
            dir.children.retain(|c| c.name != name);
        }
    }

    pub fn rename(&mut self, path: &[String], old: &str, new: &str) {
        if let Some(dir) = self.get_mut(path)
            && let Some(n) = dir.children.iter_mut().find(|c| c.name == old)
        {
            n.name = new.into();
        }
    }

    pub fn set_perms(&mut self, path: &[String], name: &str, perms: String) {
        if let Some(dir) = self.get_mut(path)
            && let Some(n) = dir.children.iter_mut().find(|c| c.name == name)
        {
            n.perms = perms;
        }
    }
}

pub fn path_from(s: &str) -> Vec<String> {
    s.split('/').filter(|p| !p.is_empty()).map(String::from).collect()
}

pub fn local_fs() -> MockFs {
    let site = Node::dir(
        "kundenportal",
        "27.11.2026 18:12",
        vec![
            Node::dir(
                "assets",
                "27.11.2026 18:10",
                vec![
                    Node::file("app.css", 48_211, "27.11.2026 18:10"),
                    Node::file("app.js", 212_904, "27.11.2026 18:10"),
                    Node::file("logo.svg", 4_102, "02.10.2026 09:44"),
                ],
            ),
            Node::dir(
                "images",
                "20.11.2026 11:02",
                vec![
                    Node::file("hero.webp", 381_220, "20.11.2026 11:02"),
                    Node::file("team.jpg", 1_204_331, "14.09.2026 16:20"),
                ],
            ),
            Node::file("index.html", 18_442, "27.11.2026 18:12"),
            Node::file("kontakt.html", 9_871, "21.11.2026 10:05"),
            Node::file(".htaccess", 1_204, "03.06.2026 08:30"),
            Node::file("robots.txt", 88, "03.06.2026 08:30"),
            Node::file("sitemap.xml", 3_410, "27.11.2026 18:12"),
        ],
    );
    let root = Node::dir(
        "",
        "",
        vec![Node::dir(
            "home",
            "01.01.2026 00:00",
            vec![Node::dir(
                "maxim",
                "28.11.2026 09:00",
                vec![
                    Node::dir(
                        "Downloads",
                        "28.11.2026 08:41",
                        vec![
                            Node::file("rechnung-2026-11.pdf", 182_330, "28.11.2026 08:41"),
                            Node::file("backup-shop.zip", 84_120_331, "26.11.2026 22:15"),
                        ],
                    ),
                    Node::dir(
                        "Dokumente",
                        "12.11.2026 14:03",
                        vec![Node::file("notizen.md", 2_301, "12.11.2026 14:03")],
                    ),
                    Node::dir(
                        "projekte",
                        "27.11.2026 18:12",
                        vec![
                            site,
                            Node::dir(
                                "shop-theme",
                                "25.11.2026 13:40",
                                vec![Node::file("theme.zip", 5_830_112, "25.11.2026 13:40")],
                            ),
                        ],
                    ),
                    Node::file(".bashrc", 3_771, "28.11.2026 09:00"),
                ],
            )],
        )],
    );
    MockFs { root }
}

pub fn remote_fs() -> MockFs {
    let html = Node::dir(
        "html",
        "26.11.2026 07:55",
        vec![
            Node::dir(
                "assets",
                "26.11.2026 07:55",
                vec![
                    Node::file("app.css", 47_980, "26.11.2026 07:55"),
                    Node::file("app.js", 210_114, "26.11.2026 07:55"),
                    Node::file("logo.svg", 4_102, "02.10.2026 09:50"),
                ],
            ),
            Node::dir(
                "images",
                "14.09.2026 16:31",
                vec![Node::file("team.jpg", 1_204_331, "14.09.2026 16:31")],
            ),
            Node::dir("cgi-bin", "03.06.2026 08:30", vec![]),
            Node::file("index.html", 18_102, "26.11.2026 07:55"),
            Node::file("kontakt.html", 9_871, "21.11.2026 10:09"),
            Node::file(".htaccess", 1_204, "03.06.2026 08:31"),
            Node::file("favicon.ico", 15_086, "03.06.2026 08:31"),
        ],
    );
    let root = Node::dir(
        "",
        "",
        vec![
            Node::dir(
                "var",
                "",
                vec![Node::dir(
                    "www",
                    "26.11.2026 07:55",
                    vec![
                        html,
                        Node::dir(
                            "logs",
                            "28.11.2026 06:00",
                            vec![
                                Node::file("access.log", 12_402_114, "28.11.2026 06:00"),
                                Node::file("error.log", 88_213, "27.11.2026 23:41"),
                            ],
                        ),
                        Node::file("backup.sql", 31_442_090, "20.11.2026 03:00"),
                    ],
                )],
            ),
            Node::dir("home", "", vec![]),
        ],
    );
    MockFs { root }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Sftp,
    Ftps,
    Ftp,
}

impl Protocol {
    pub const ALL: [Protocol; 3] = [Protocol::Sftp, Protocol::Ftps, Protocol::Ftp];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sftp => "SFTP",
            Self::Ftps => "FTPS",
            Self::Ftp => "FTP",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Self::Sftp => 22,
            Self::Ftps | Self::Ftp => 21,
        }
    }

    pub fn encrypted(self) -> bool {
        !matches!(self, Self::Ftp)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthKind {
    Password,
    KeyFile,
    Agent,
    AskEveryTime,
}

impl AuthKind {
    pub const ALL: [AuthKind; 4] = [
        AuthKind::Password,
        AuthKind::KeyFile,
        AuthKind::Agent,
        AuthKind::AskEveryTime,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Password => "Passwort (Schlüsselbund)",
            Self::KeyFile => "SSH-Schlüsseldatei",
            Self::Agent => "SSH-Agent",
            Self::AskEveryTime => "Jedes Mal fragen",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Site {
    pub id: u32,
    pub name: String,
    pub group: String,
    pub protocol: Protocol,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: AuthKind,
    pub remote_dir: String,
    pub local_dir: String,
    pub host_key_known: bool,
}

pub fn sites() -> Vec<Site> {
    let s = |id, name: &str, group: &str, protocol, host: &str, user: &str, auth, remote: &str, known| Site {
        id,
        name: name.into(),
        group: group.into(),
        protocol,
        host: host.into(),
        port: Protocol::default_port(protocol),
        user: user.into(),
        auth,
        remote_dir: remote.into(),
        local_dir: "/home/user/projekte/kundenportal".into(),
        host_key_known: known,
    };
    vec![
        s(
            1,
            "Kundenportal Live",
            "Kunden",
            Protocol::Sftp,
            "portal.beispiel-kunde.de",
            "deploy",
            AuthKind::KeyFile,
            "/var/www/html",
            true,
        ),
        s(
            2,
            "Kundenportal Staging",
            "Kunden",
            Protocol::Sftp,
            "staging.beispiel-kunde.de",
            "deploy",
            AuthKind::KeyFile,
            "/var/www/html",
            false,
        ),
        s(
            3,
            "Bäckerei Webspace",
            "Kunden",
            Protocol::Ftps,
            "ftp.baeckerei-beispiel.de",
            "web42",
            AuthKind::Password,
            "/var/www/html",
            true,
        ),
        s(
            4,
            "Shop Staging",
            "Eigene",
            Protocol::Sftp,
            "pc-staging.example.com",
            "ssh-user",
            AuthKind::Password,
            "/var/www/html",
            true,
        ),
        s(
            5,
            "NAS Zuhause",
            "Eigene",
            Protocol::Sftp,
            "nas.local",
            "maxim",
            AuthKind::Agent,
            "/var/www",
            true,
        ),
        s(
            6,
            "Alter Webspace",
            "Archiv",
            Protocol::Ftp,
            "ftp.altes-hosting.de",
            "kunde123",
            AuthKind::AskEveryTime,
            "/var/www/html",
            true,
        ),
    ]
}

pub fn fingerprint(site: &Site) -> String {
    // Deterministic fake fingerprint so the dialog looks real.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in site.host.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::from("SHA256:");
    for i in 0..43 {
        h = h.rotate_left(7).wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(i);
        out.push(char::from(alphabet[(h % 64) as usize]));
    }
    out
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    let s = if v >= 100.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    };
    format!("{} {}", s.replace('.', ","), UNITS[i])
}
