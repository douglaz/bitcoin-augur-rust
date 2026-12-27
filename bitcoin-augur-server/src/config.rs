//! Settings from flags, the environment and configuration files

use anyhow::{anyhow, bail, ensure, Context, Result};
use bitcoin_augur::FeeEstimator;
use config::{Config, ConfigError, File, Value, ValueKind};
use std::ffi::OsString;
use std::fmt::Display;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use crate::bitcoin::{BitcoinRpcConfig, RpcAuth};
use crate::cli::Cli;

/// Configuration files that are read, if they exist, when none is named. The last one wins.
const DEFAULT_FILES: [&str; 3] = ["augur.toml", "augur.yaml", "augur.json"];

/// Settings that are text. In a file they must not look like anything else, see [`Sources::file`].
const TEXTS: [&str; 7] = [
    "server.host",
    "bitcoin_rpc.url",
    "bitcoin_rpc.username",
    "bitcoin_rpc.password",
    "bitcoin_rpc.cookie_file",
    "persistence.data_directory",
    "log.filter",
];

/// Application configuration
#[derive(Debug, Clone)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub bitcoin_rpc: BitcoinRpcConfig,
    pub data_directory: PathBuf,
    /// Days to keep old snapshots
    pub cleanup_days: i64,
    pub init_from_store: bool,
    /// Time between two collections
    pub interval: Duration,
    /// Fee floor in sat/vB
    pub min_fee_rate: f64,
    pub test_mode: bool,
    pub log_filter: String,
}

impl AppConfig {
    /// Takes each setting from its flag, else its environment variable, else the configuration
    /// file, else the default. `env` looks up an environment variable.
    pub fn load(cli: &Cli, env: &dyn Fn(&str) -> Option<OsString>) -> Result<Self> {
        let sources = Sources::new(cli, env)?;
        let (host, port) = sources.address()?;
        let rpc_url = sources.rpc_url()?;
        let interval_ms = sources.get("collector.interval_ms", 30_000)?;
        // Quotes need two snapshots within 30 minutes, and the names of stored ones have whole seconds.
        ensure!(
            (1000..30 * 60 * 1000).contains(&interval_ms),
            "The collection interval (--interval-secs, collector.interval_ms) must be at least \
             1 second and below 30 minutes"
        );
        let cleanup_days = sources.get("persistence.cleanup_days", 30)?;
        ensure!(
            cleanup_days >= 0,
            "The retention (--cleanup-days, persistence.cleanup_days) must not be negative, \
             was {cleanup_days}"
        );
        let test_mode = sources.get("test_mode.enabled", false)?;
        // A real run must not read invented snapshots as history.
        let data_directory = if test_mode {
            "mempool_data_test"
        } else {
            "mempool_data"
        };
        // Without an effect, but a wrong value is still a mistake.
        sources.get("test_mode.use_mock_data", false)?;

        Ok(Self {
            host,
            port,
            bitcoin_rpc: BitcoinRpcConfig {
                auth: sources.rpc_auth(&rpc_url)?,
                url: rpc_url.into(),
                connect_timeout: sources.timeout("bitcoin_rpc.connect_timeout_secs", 10)?,
                timeout: sources.timeout("bitcoin_rpc.timeout_secs", 120)?,
            },
            data_directory: sources.get("persistence.data_directory", data_directory.into())?,
            cleanup_days,
            init_from_store: sources.get("persistence.init_from_store", false)?,
            interval: Duration::from_millis(interval_ms),
            min_fee_rate: sources
                .get("collector.min_fee_rate", FeeEstimator::DEFAULT_MIN_FEE_RATE)?,
            test_mode,
            log_filter: sources.get(
                "log.filter",
                "bitcoin_augur_server=info,bitcoin_augur=info".to_string(),
            )?,
        })
    }
}

/// Host and port of the server from the same places, without a look at the other settings.
pub fn load_address(cli: &Cli, env: &dyn Fn(&str) -> Option<OsString>) -> Result<(String, u16)> {
    Sources::new(cli, env)?.address()
}

/// Reads the named configuration file, or the default ones.
fn read_files(cli: &Cli, env: &dyn Fn(&str) -> Option<OsString>) -> Result<Config> {
    let named = match &cli.config {
        Some(path) => Some(path.clone()),
        None => variable(env, "AUGUR_CONFIG")?,
    };
    let mut builder = Config::builder();
    if let Some(path) = &named {
        builder = builder.add_source(File::from(Path::new(path)));
    } else {
        for path in DEFAULT_FILES.map(Path::new) {
            if path.exists() {
                builder = builder.add_source(File::from(path));
            }
        }
    }
    builder.build().map_err(|e| match e {
        ConfigError::FileParse { uri, cause } => {
            // Some parsers quote the line, which may hold the password, in lines with a bar.
            let cause = cause.to_string();
            let reason: Vec<_> = cause.lines().filter(|line| !line.contains('|')).collect();
            anyhow!(
                "Failed to read {file}: {reason}",
                file = uri.unwrap_or_default(),
                reason = reason.join(" ")
            )
        }
        e => anyhow!(e),
    })
}

/// Reads an environment variable. An empty one counts as not set.
fn variable(env: &dyn Fn(&str) -> Option<OsString>, name: &str) -> Result<Option<String>> {
    env(name)
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .into_string()
                .map_err(|_| anyhow!("The environment variable {name} is not valid UTF-8"))
        })
        .transpose()
}

struct Sources<'a> {
    flags: Vec<(&'static str, Option<String>)>,
    env: &'a dyn Fn(&str) -> Option<OsString>,
    file: Config,
}

impl<'a> Sources<'a> {
    fn new(cli: &Cli, env: &'a dyn Fn(&str) -> Option<OsString>) -> Result<Self> {
        let sources = Self {
            flags: cli.settings(),
            env,
            file: read_files(cli, env)?,
        };
        sources.refuse_unknown_keys()?;
        Ok(sources)
    }

    fn address(&self) -> Result<(String, u16)> {
        let host = self.get("server.host", "0.0.0.0".to_string())?;
        Ok((host, self.get("server.port", 8080)?))
    }

    fn flag(&self, key: &str) -> Result<Option<String>> {
        let flag = self.flags.iter().find(|(name, _)| *name == key);
        Ok(flag.and_then(|(_, value)| value.clone()))
    }

    /// The variable for `server.port` is `AUGUR_SERVER_PORT`. Three have a second name.
    fn env(&self, key: &str) -> Result<Option<String>> {
        let name = format!("AUGUR_{}", key.replace('.', "_").to_uppercase());
        let second_name = match key {
            "bitcoin_rpc.username" => "BITCOIN_RPC_USERNAME",
            "bitcoin_rpc.password" => "BITCOIN_RPC_PASSWORD",
            "log.filter" => "RUST_LOG",
            _ => return variable(self.env, &name),
        };
        Ok(variable(self.env, &name)?.or(variable(self.env, second_name)?))
    }

    /// An empty value counts as not set. A text that the file format reads as a number is refused:
    /// what was written is lost by then, so the password `1e5` would become `100000`.
    fn file(&self, key: &str) -> Result<Option<String>> {
        match self.file.get::<Value>(key) {
            Err(ConfigError::NotFound(_)) => Ok(None),
            Ok(value) if value.kind == ValueKind::Nil => Ok(None),
            Ok(value) => {
                ensure!(
                    !TEXTS.contains(&key) || matches!(value.kind, ValueKind::String(_)),
                    "{key} in the configuration file must be a text. Put it in quotes, because \
                     without them it is read as something else, such as a number"
                );
                let text = value.into_string().map_err(|_| {
                    anyhow!("{key} in the configuration file must be a single value")
                })?;
                Ok(Some(text).filter(|text| !text.is_empty()))
            }
            Err(e) => Err(e).with_context(|| format!("Failed to read {key}")),
        }
    }

    fn get<T: FromStr<Err: Display>>(&self, key: &str, default: T) -> Result<T> {
        let value = match self.flag(key)? {
            Some(value) => Some(value),
            None => match self.env(key)? {
                Some(value) => Some(value),
                None => self.file(key)?,
            },
        };
        let Some(value) = value else {
            return Ok(default);
        };
        value.parse().map_err(|e| {
            if key == "server.port" && value.contains("://") {
                return anyhow!(
                    "AUGUR_SERVER_PORT is {value:?}. Kubernetes sets that for a service called \
                     augur-server. Set enableServiceLinks: false for the pod, use --port, or \
                     rename the service"
                );
            }
            anyhow!("Invalid value {value:?} for {key}: {e}")
        })
    }

    fn timeout(&self, key: &str, default_secs: u64) -> Result<Duration> {
        let secs = self.get(key, default_secs)?;
        ensure!(secs > 0, "{key} must be above 0");
        Ok(Duration::from_secs(secs))
    }

    fn refuse_unknown_keys(&self) -> Result<()> {
        let known = |key: &str| self.flags.iter().any(|(name, _)| *name == key);
        // Without a space after the colon, the value is a part of the key and may be a password.
        let shown = |key: &str| key.split(':').next().unwrap_or_default().to_string();
        for (section, value) in self.file.cache.clone().into_table()? {
            let prefix = format!("{section}.");
            ensure!(
                self.flags.iter().any(|(name, _)| name.starts_with(&prefix)),
                "Unknown key in the configuration file: {key}",
                key = shown(&section)
            );
            if value.kind == ValueKind::Nil {
                continue;
            }
            let keys = value
                .into_table()
                .map_err(|_| anyhow!("{section} in the configuration file must hold keys"))?;
            for key in keys.keys().map(|key| format!("{prefix}{key}")) {
                ensure!(
                    known(&key),
                    "Unknown key in the configuration file: {key}",
                    key = shown(&key)
                );
            }
        }
        Ok(())
    }

    fn rpc_url(&self) -> Result<reqwest::Url> {
        let url = self.get("bitcoin_rpc.url", "http://localhost:8332".to_string())?;
        // The value stays out of the messages, because it may hold a password.
        let parsed = reqwest::Url::parse(&url).context("bitcoin_rpc.url is not a valid URL")?;
        ensure!(
            matches!(parsed.scheme(), "http" | "https"),
            "bitcoin_rpc.url must start with http:// or https://"
        );
        ensure!(
            parsed.username().is_empty() && parsed.password().is_none(),
            "bitcoin_rpc.url must not contain credentials, use bitcoin_rpc.username and \
             bitcoin_rpc.password"
        );
        Ok(parsed)
    }

    /// The first source with any credentials decides between a cookie file and a password.
    fn rpc_auth(&self, url: &reqwest::Url) -> Result<RpcAuth> {
        let [username, password, cookie_file] = [
            "bitcoin_rpc.username",
            "bitcoin_rpc.password",
            "bitcoin_rpc.cookie_file",
        ];
        for source in [Self::flag, Self::env, Self::file] {
            let cookie = source(self, cookie_file)?;
            if source(self, username)?.is_some() || source(self, password)?.is_some() {
                if cookie.is_some() {
                    bail!("Set either {cookie_file} or {username} and {password}, not both");
                }
                return Ok(RpcAuth::Password {
                    username: self.get(username, String::new())?,
                    password: self.get(password, String::new())?,
                });
            }
            if let Some(path) = cookie {
                return Ok(RpcAuth::CookieFile(path.into()));
            }
        }
        // The cookie of a local node must not be sent to another machine.
        let host = url.host_str().unwrap_or_default();
        let address = host.trim_matches(['[', ']']).parse::<IpAddr>();
        ensure!(
            host == "localhost" || address.is_ok_and(|address| address.is_loopback()),
            "bitcoin_rpc.url names another machine, so set {username} and {password}, or {cookie_file}"
        );
        Ok(match dirs::home_dir() {
            Some(home) => RpcAuth::CookieFile(home.join(".bitcoin").join(".cookie")),
            None => RpcAuth::Password {
                username: String::new(),
                password: String::new(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::collections::HashMap;
    use tempfile::TempDir;

    /// Loads settings from flags, environment variables and the text of a YAML file.
    fn load(flags: &[&str], env: &[(&str, &str)], yaml: &str) -> Result<AppConfig> {
        let dir = TempDir::new()?;
        let path = dir.path().join("augur-test.yaml");
        std::fs::write(&path, yaml)?;
        let mut args = vec!["server", "--config", path.to_str().unwrap()];
        args.extend(flags);
        let env: HashMap<_, _> = env.iter().copied().collect();
        AppConfig::load(&Cli::try_parse_from(args)?, &|name| {
            env.get(name).map(OsString::from)
        })
    }

    fn error(flags: &[&str], env: &[(&str, &str)], yaml: &str) -> String {
        format!("{:#}", load(flags, env, yaml).unwrap_err())
    }

    /// Checks default, file, environment and flag of one setting, each with the lower ones set.
    fn check_order(key: &str, flag: &str, variable: &str, values: [&str; 4]) {
        let shown = |flags: &[&str], env: &[(&str, &str)], yaml: &str| {
            format!("{:?}", load(flags, env, yaml).unwrap())
        };
        let [default, file, env, from_flag] = values;
        let (section, name) = key.split_once('.').unwrap();
        let yaml = format!("{section}:\n  {name}: {file}\n");
        let flag = match from_flag {
            "true" => flag.to_string(),
            value => format!("{flag}={value}"),
        };
        let seen = [
            shown(&[], &[], ""),
            shown(&[], &[], &yaml),
            shown(&[], &[(variable, env)], &yaml),
            shown(&[&flag], &[(variable, env)], &yaml),
        ];
        for (seen, value) in seen.iter().zip([default, file, env, from_flag]) {
            // Durations are shown with a unit.
            let field = match key {
                "collector.interval_ms" => format!("interval: {}s", &value[..value.len() - 3]),
                "bitcoin_rpc.connect_timeout_secs" => format!("connect_timeout: {value}s"),
                "bitcoin_rpc.timeout_secs" => format!(" timeout: {value}s"),
                "test_mode.enabled" => format!("test_mode: {value}"),
                "log.filter" => format!("log_filter: {value:?}"),
                _ if value.parse::<f64>().is_ok() || value.parse::<bool>().is_ok() => {
                    format!("{name}: {value}")
                }
                _ => format!("{name}: {value:?}"),
            };
            assert!(seen.contains(&field), "{field} not in {seen}");
        }
    }

    #[test]
    fn flag_wins_over_environment_over_file_over_default() {
        let urls = [
            "http://localhost:8332",
            "http://localhost:1",
            "http://localhost:2",
            "http://localhost:3",
        ];
        let filters = [
            "bitcoin_augur_server=info,bitcoin_augur=info",
            "warn",
            "error",
            "off",
        ];
        let rates = ["1.0", "0.1", "0.2", "0.3"];
        // A switch can only be turned on by its flag.
        let switch = ["false", "true", "false", "true"];
        for (key, flag, values) in [
            ("server.host", "--host", ["0.0.0.0", "f", "e", "c"]),
            ("server.port", "--port", ["8080", "1", "2", "3"]),
            ("bitcoin_rpc.url", "--rpc-url", urls),
            (
                "bitcoin_rpc.connect_timeout_secs",
                "--rpc-connect-timeout-secs",
                ["10", "1", "2", "3"],
            ),
            (
                "bitcoin_rpc.timeout_secs",
                "--rpc-timeout-secs",
                ["120", "1", "2", "3"],
            ),
            (
                "persistence.data_directory",
                "--data-dir",
                ["mempool_data", "f", "e", "c"],
            ),
            (
                "persistence.cleanup_days",
                "--cleanup-days",
                ["30", "0", "2", "3"],
            ),
            ("persistence.init_from_store", "--init-from-store", switch),
            ("collector.min_fee_rate", "--min-fee-rate", rates),
            ("test_mode.enabled", "--test-mode", switch),
            ("log.filter", "--log-filter", filters),
        ] {
            let variable = format!("AUGUR_{}", key.replace('.', "_").to_uppercase());
            check_order(key, flag, &variable, values);
        }
        check_order("log.filter", "--log-filter", "RUST_LOG", filters);
        // The flag counts in seconds.
        let interval = |flags: &[&str], env: &[(&str, &str)], yaml| {
            load(flags, env, yaml).unwrap().interval.as_millis()
        };
        let (yaml, env) = (
            "collector: {interval_ms: 1500}",
            [("AUGUR_COLLECTOR_INTERVAL_MS", "2500")],
        );
        assert_eq!(interval(&[], &[], ""), 30_000);
        assert_eq!(interval(&[], &[], yaml), 1500);
        assert_eq!(interval(&[], &env, yaml), 2500);
        assert_eq!(interval(&["--interval-secs", "3"], &env, yaml), 3000);
        // A value that is not used can't stop the start.
        assert_eq!(interval(&[], &env, "collector: {interval_ms: [1]}"), 2500);
    }

    #[test]
    fn credentials_come_from_the_first_source_that_has_any() {
        let auth = |flags: &[&str], env: &[(&str, &str)], yaml: &str| {
            load(flags, env, yaml).unwrap().bitcoin_rpc.auth
        };
        let password = |username: &str, password: &str| RpcAuth::Password {
            username: username.into(),
            password: password.into(),
        };
        let cookie = |path: &str| RpcAuth::CookieFile(path.into());
        let file = "bitcoin_rpc: {username: fu, password: fp}";
        let file_cookie = "bitcoin_rpc: {cookie_file: fc}";
        let env = [
            ("BITCOIN_RPC_USERNAME", "eu"),
            ("BITCOIN_RPC_PASSWORD", "ep"),
        ];
        let augur_env = [
            env[0],
            env[1],
            ("AUGUR_BITCOIN_RPC_USERNAME", "au"),
            ("AUGUR_BITCOIN_RPC_PASSWORD", "ap"),
        ];
        let env_cookie = [("AUGUR_BITCOIN_RPC_COOKIE_FILE", "ec")];
        let flags = ["--rpc-username=cu", "--rpc-password=cp"];

        let default = dirs::home_dir().unwrap().join(".bitcoin/.cookie");
        assert_eq!(auth(&[], &[], ""), RpcAuth::CookieFile(default.clone()));
        let empty = "bitcoin_rpc: {username: '', password: }";
        assert_eq!(auth(&[], &[], empty), RpcAuth::CookieFile(default.clone()));
        for local in ["http://127.0.0.1:8332", "http://[::1]:8332"] {
            let auth = auth(&["--rpc-url", local], &[], "");
            assert_eq!(auth, RpcAuth::CookieFile(default.clone()));
        }
        for other in [
            "http://node:8332",
            "http://10.0.0.2",
            "http://localhost.example",
        ] {
            let flags = ["--rpc-url", other];
            assert!(error(&flags, &[], "").contains("names another machine"));
            assert_eq!(auth(&flags, &[], file_cookie), cookie("fc"));
        }

        assert_eq!(auth(&[], &[], file), password("fu", "fp"));
        assert_eq!(auth(&[], &env, file), password("eu", "ep"));
        assert_eq!(auth(&[], &augur_env, file), password("au", "ap"));
        assert_eq!(auth(&flags, &augur_env, file), password("cu", "cp"));
        assert_eq!(auth(&[], &env[1..], file), password("fu", "ep"));
        assert_eq!(auth(&[], &[], file_cookie), cookie("fc"));
        assert_eq!(auth(&[], &env, file_cookie), password("eu", "ep"));
        assert_eq!(auth(&[], &env_cookie, file), cookie("ec"));
        let flag_cookie = ["--rpc-cookie-file=cc"];
        assert_eq!(auth(&flag_cookie, &augur_env, file), cookie("cc"));

        let both = "bitcoin_rpc: {username: u, cookie_file: c}";
        assert!(error(&[], &[], both).contains("not both"));
    }

    #[test]
    fn bad_settings_are_refused_by_name() {
        for (yaml, expected) in [
            ("collector: {interval_ms: 0}", "collector.interval_ms"),
            ("collector: {interval_ms: 999}", "at least 1 second"),
            ("collector: {interval_ms: 1800000}", "below 30 minutes"),
            (
                "persistence: {cleanup_days: -1}",
                "must not be negative, was -1",
            ),
            ("bitcoin_rpc: {timeout_secs: 0}", "bitcoin_rpc.timeout_secs"),
            ("server: {port: 70000}", "\"70000\" for server.port"),
            ("server: {port: [1]}", "server.port"),
            ("server: 1", "server"),
            (
                "server: {prot: 1}",
                "Unknown key in the configuration file: server.prot",
            ),
            (
                "servers: {port: 1}",
                "Unknown key in the configuration file: servers",
            ),
            ("port: 1", "Unknown key in the configuration file: port"),
            ("bitcoin_rpc: {url: 'localhost:8332'}", "bitcoin_rpc.url"),
            ("bitcoin_rpc: {url: 'nonsense'}", "bitcoin_rpc.url"),
        ] {
            let error = error(&[], &[], yaml);
            assert!(error.contains(expected), "{yaml}: {error}");
        }
        assert!(error(&["--interval-secs=0"], &[], "").contains("--interval-secs"));
        assert!(error(&["--cleanup-days=-1"], &[], "").contains("--cleanup-days"));
        let bad_port = [("AUGUR_SERVER_PORT", "http")];
        assert!(error(&[], &bad_port, "").contains("server.port"));

        let missing = |cli: &Cli, env: &dyn Fn(&str) -> Option<OsString>| {
            format!("{:#}", AppConfig::load(cli, env).unwrap_err())
        };
        let cli = Cli::parse_from(["server", "--config", "/missing.yaml"]);
        assert!(missing(&cli, &|_| None).contains("missing.yaml\" not found"));
        let cli = Cli::parse_from(["server"]);
        let env = |name: &str| (name == "AUGUR_CONFIG").then(|| "/missing.yaml".into());
        assert!(missing(&cli, &env).contains("missing.yaml\" not found"));
    }

    #[test]
    fn text_that_yaml_reads_as_a_number_must_be_quoted() {
        for password in [
            "1e5",
            "0123",
            "0x1F",
            "12345678901234567890",
            "1.10",
            "true",
        ] {
            for key in ["username", "password"] {
                let error = error(&[], &[], &format!("bitcoin_rpc: {{{key}: {password}}}"));
                assert!(error.contains("in quotes"), "{error}");
                assert!(error.contains(&format!("bitcoin_rpc.{key}")), "{error}");
                assert!(!error.contains(password), "{error}");
            }
            let quoted = format!("bitcoin_rpc: {{username: u, password: '{password}'}}");
            let expected = RpcAuth::Password {
                username: "u".into(),
                password: password.into(),
            };
            let config = load(&[], &[], &quoted).unwrap();
            assert!(config.bitcoin_rpc.auth == expected, "{password}");
        }
    }

    #[test]
    fn test_mode_keeps_its_data_apart() {
        let folder = |flags: &[&str]| load(flags, &[], "").unwrap().data_directory;
        assert_eq!(folder(&[]), PathBuf::from("mempool_data"));
        assert_eq!(folder(&["--test-mode"]), PathBuf::from("mempool_data_test"));
        assert_eq!(folder(&["--test-mode", "--data-dir=d"]), PathBuf::from("d"));
    }

    #[test]
    fn a_port_set_by_kubernetes_is_explained() {
        let env = [("AUGUR_SERVER_PORT", "tcp://10.96.0.12:8080")];
        let error = error(&[], &env, "");
        assert!(error.contains("Kubernetes"), "{error}");
        assert!(error.contains("enableServiceLinks: false"), "{error}");
        assert_eq!(load(&["--port=81"], &env, "").unwrap().port, 81);
    }

    #[test]
    fn passwords_are_never_shown() {
        let config = load(&["--rpc-username=u", "--rpc-password=hunter2"], &[], "").unwrap();
        assert!(format!("{config:?} {config:#?}").contains("[redacted]"));
        assert!(!format!("{config:?} {config:#?}").contains("hunter2"));

        let url = "--rpc-url=https://node:81/hunter2?key=hunter2";
        let token = load(&[url, "--rpc-username=u", "--rpc-password=p"], &[], "").unwrap();
        let shown = format!("{token:?} {token:#?}");
        assert!(shown.contains("https://node:81") && !shown.contains("hunter2"));

        let in_url = "bitcoin_rpc: {url: 'http://u:hunter2@localhost:8332'}";
        assert!(!error(&[], &[], in_url).contains("hunter2"));

        // Without the space, YAML reads the password as a part of the key.
        for typo in ["bitcoin_rpc: {password:hunter2}", "{password:hunter2}"] {
            let error = error(&[], &[], typo);
            assert!(
                error.contains("password") && !error.contains("hunter2"),
                "{error}"
            );
        }

        let dir = TempDir::new().unwrap();
        for name in ["c.toml", "c.json", "c.json5", "c.ron", "c.ini", "c.yaml"] {
            let path = dir.path().join(name);
            std::fs::write(&path, "[bitcoin_rpc]\npassword = \"hunter2").unwrap();
            let cli = Cli::parse_from(["server", "--config", path.to_str().unwrap()]);
            if let Err(e) = AppConfig::load(&cli, &|_| None) {
                let error = format!("{e:#}");
                assert!(error.contains(name), "{error}");
                assert!(!error.contains("hunter2"), "{error}");
            }
        }
    }

    #[test]
    fn the_example_file_holds_the_defaults() {
        let example = include_str!("../config/default.yaml");
        let (example, default) = (load(&[], &[], example), load(&[], &[], ""));
        assert_eq!(
            format!("{:?}", example.unwrap()),
            format!("{:?}", default.unwrap())
        );
    }
}
