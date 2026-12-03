use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Clone, PartialEq, Eq)]
pub struct NasConfig {
    pub url: String,
    pub user: String,
    pub password: String,
    pub proxy: Option<String>,
}

impl std::fmt::Debug for NasConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NasConfig")
            .field("url", &self.url)
            .field("user", &self.user)
            .field("password", &"***")
            .field("proxy", &self.proxy)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub data_dir: PathBuf,
    pub state_dir: PathBuf,
    pub listen: SocketAddr,
    pub author: String,
    pub nas: Option<NasConfig>,
}

const DEFAULT_LISTEN: &str = "127.0.0.1:8787";
const DEFAULT_AUTHOR: &str = "Claude";

impl Config {
    /// POWERTODO_MCP_DATA_DIR (required), POWERTODO_MCP_STATE_DIR (required),
    /// POWERTODO_MCP_LISTEN (default 127.0.0.1:8787), POWERTODO_MCP_AUTHOR (default "Claude"),
    /// POWERTODO_NAS_URL / POWERTODO_NAS_USER / POWERTODO_NAS_PASSWORD (all three or none),
    /// POWERTODO_NAS_PROXY (optional, e.g. socks5h://127.0.0.1:1055).
    pub fn from_env() -> Result<Config, String> {
        Config::from_vars(|k| std::env::var(k).ok())
    }

    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Config, String> {
        // Empty values count as unset.
        let get = |k: &str| get(k).filter(|v| !v.trim().is_empty());
        let required = |k: &str| get(k).ok_or_else(|| format!("{k} is required"));
        let data_dir = PathBuf::from(required("POWERTODO_MCP_DATA_DIR")?);
        let state_dir = PathBuf::from(required("POWERTODO_MCP_STATE_DIR")?);
        let listen_text = get("POWERTODO_MCP_LISTEN").unwrap_or_else(|| DEFAULT_LISTEN.into());
        let listen: SocketAddr = listen_text
            .parse()
            .map_err(|e| format!("POWERTODO_MCP_LISTEN is not an address ({listen_text}): {e}"))?;
        let author = get("POWERTODO_MCP_AUTHOR").unwrap_or_else(|| DEFAULT_AUTHOR.into());

        let url = get("POWERTODO_NAS_URL");
        let user = get("POWERTODO_NAS_USER");
        let password = get("POWERTODO_NAS_PASSWORD");
        let nas = match (url, user, password) {
            (None, None, None) => None,
            (Some(url), Some(user), Some(password)) => Some(NasConfig {
                url,
                user,
                password,
                proxy: get("POWERTODO_NAS_PROXY"),
            }),
            (url, user, password) => {
                let missing: Vec<&str> = [
                    ("POWERTODO_NAS_URL", url.is_none()),
                    ("POWERTODO_NAS_USER", user.is_none()),
                    ("POWERTODO_NAS_PASSWORD", password.is_none()),
                ]
                .into_iter()
                .filter(|(_, m)| *m)
                .map(|(k, _)| k)
                .collect();
                return Err(format!(
                    "POWERTODO_NAS_URL, POWERTODO_NAS_USER and POWERTODO_NAS_PASSWORD must be set together; missing: {}",
                    missing.join(", ")
                ));
            }
        };
        Ok(Config {
            data_dir,
            state_dir,
            listen,
            author,
            nas,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(pairs: &[(&str, &str)]) -> Result<Config, String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::from_vars(|k| m.get(k).cloned())
    }

    const BASE: [(&str, &str); 2] = [
        ("POWERTODO_MCP_DATA_DIR", "/data"),
        ("POWERTODO_MCP_STATE_DIR", "/state"),
    ];

    #[test]
    fn defaults() {
        let c = cfg(&BASE).unwrap();
        assert_eq!(c.data_dir, PathBuf::from("/data"));
        assert_eq!(c.state_dir, PathBuf::from("/state"));
        assert_eq!(c.listen, "127.0.0.1:8787".parse().unwrap());
        assert_eq!(c.author, "Claude");
        assert_eq!(c.nas, None);
    }

    #[test]
    fn missing_dirs_name_the_variable() {
        let e = cfg(&[("POWERTODO_MCP_STATE_DIR", "/s")]).unwrap_err();
        assert!(e.contains("POWERTODO_MCP_DATA_DIR"), "{e}");
        let e = cfg(&[("POWERTODO_MCP_DATA_DIR", "/d")]).unwrap_err();
        assert!(e.contains("POWERTODO_MCP_STATE_DIR"), "{e}");
    }

    #[test]
    fn overrides_and_bad_listen() {
        let mut v = BASE.to_vec();
        v.push(("POWERTODO_MCP_LISTEN", "127.0.0.1:9000"));
        v.push(("POWERTODO_MCP_AUTHOR", "Duet"));
        let c = cfg(&v).unwrap();
        assert_eq!(c.listen.port(), 9000);
        assert_eq!(c.author, "Duet");
        let mut v = BASE.to_vec();
        v.push(("POWERTODO_MCP_LISTEN", "nope"));
        assert!(cfg(&v).unwrap_err().contains("POWERTODO_MCP_LISTEN"));
    }

    #[test]
    fn partial_nas_settings_are_an_error() {
        for set in [
            vec![("POWERTODO_NAS_URL", "https://nas")],
            vec![
                ("POWERTODO_NAS_URL", "https://nas"),
                ("POWERTODO_NAS_USER", "u"),
            ],
            vec![("POWERTODO_NAS_PASSWORD", "p")],
        ] {
            let mut v = BASE.to_vec();
            v.extend(set);
            let e = cfg(&v).unwrap_err();
            assert!(e.contains("POWERTODO_NAS_"), "{e}");
        }
    }

    #[test]
    fn full_nas_settings() {
        let mut v = BASE.to_vec();
        v.extend([
            ("POWERTODO_NAS_URL", "https://nas"),
            ("POWERTODO_NAS_USER", "u"),
            ("POWERTODO_NAS_PASSWORD", "p"),
        ]);
        let n = cfg(&v).unwrap().nas.unwrap();
        assert_eq!(
            (n.url.as_str(), n.user.as_str(), n.password.as_str()),
            ("https://nas", "u", "p")
        );
        assert_eq!(n.proxy, None);
        v.push(("POWERTODO_NAS_PROXY", "socks5h://127.0.0.1:1055"));
        assert_eq!(
            cfg(&v).unwrap().nas.unwrap().proxy.as_deref(),
            Some("socks5h://127.0.0.1:1055")
        );
    }

    #[test]
    fn nas_debug_hides_the_password() {
        let n = NasConfig {
            url: "https://nas".into(),
            user: "u".into(),
            password: "s3cret".into(),
            proxy: None,
        };
        let shown = format!("{n:?}");
        assert!(!shown.contains("s3cret"), "{shown}");
        assert!(shown.contains("password: \"***\""), "{shown}");
    }
}
