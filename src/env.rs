// SPDX-License-Identifier: Apache-2.0 OR MIT

use alloc::{borrow::ToOwned as _, string::String};
use core::fmt;
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
};

use crate::{
    de::{
        BuildConfig, CargoNewConfig, Config, ConfigRootRelativePath,
        ConfigRootRelativePathTemplate, ConfigRootRelativeProgramPath, CredentialProvider,
        DocConfig, Flags, FutureIncompatReportConfig, GlobalCredentialProviders, HttpConfig,
        NetConfig, PathAndArgs, ProgressConfig, RegistriesConfigValue, RegistryConfig, StringList,
        StringOrArray, TermConfig, split_space_separated,
    },
    error::{Context as _, Error, Result},
    resolve::ResolveContext,
    value::Definition,
};

#[derive(Clone)]
pub(crate) struct Snapshot(HashMap<String, OsString>);

impl fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Skip values since they may contain sensitive data.
        f.debug_struct("Snapshot").field("keys", &self.0.keys()).finish()
    }
}

impl Snapshot {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self(HashMap::new())
    }

    pub(crate) fn from_map(vars: HashMap<String, OsString>) -> Self {
        Self(vars)
    }

    pub(crate) fn var_os(&self, key: &str) -> Option<&OsStr> {
        self.0.get(key).map(OsString::as_os_str)
    }

    #[cfg(test)]
    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }
}

impl Config {
    /// Applies configuration environment variables.
    ///
    /// **Note:** This ignores environment variables for target-specific
    /// configurations ([`self.target`](Self::target). This is because it is
    /// difficult to determine exactly which target the target-specific
    /// configuration defined in the environment variables are for.
    /// (e.g., In environment variables, `-` and `.` in the target triple are replaced by `_`)
    #[doc(hidden)] // Not public API.
    pub fn apply_env(&mut self, cx: &ResolveContext) -> Result<()> {
        for (k, v) in &cx.env.0 {
            let definition = || Some(Definition::Environment(k.clone().into()));
            let error_env_not_unicode = || Error::env_not_unicode(k, v.clone());
            let error_env_not_unicode_redacted = || Error::env_not_unicode_redacted(k);

            // https://doc.rust-lang.org/nightly/cargo/reference/config.html#alias
            if let Some(k) = k.strip_prefix("CARGO_ALIAS_") {
                self.alias.insert(
                    k.to_owned(),
                    StringList::from_string(
                        v.to_str().ok_or_else(error_env_not_unicode)?,
                        definition().as_ref(),
                    ),
                );
            }
            // https://doc.rust-lang.org/nightly/cargo/reference/config.html#credential-alias
            else if let Some(k) = k.strip_prefix("CARGO_CREDENTIAL_ALIAS_") {
                self.credential_alias.insert(
                    k.to_owned(),
                    PathAndArgs::from_string(
                        v.to_str().ok_or_else(error_env_not_unicode)?,
                        definition().as_ref(),
                    )
                    .context("invalid length 0, expected at least one element")?,
                );
            }
            // https://doc.rust-lang.org/nightly/cargo/reference/config.html#registries
            else if let Some(k) = k.strip_prefix("CARGO_REGISTRIES_") {
                if let Some(k) = k.strip_suffix("_INDEX") {
                    let v = v.to_str().ok_or_else(error_env_not_unicode)?;
                    let index = Some(v.to_owned());
                    if let Some(registries_config_value) = self.registries.get_mut(k) {
                        registries_config_value.index = index;
                    } else {
                        self.registries.insert(k.to_owned(), RegistriesConfigValue {
                            index,
                            token: None,
                            credential_provider: None,
                            min_publish_age: None,
                            protocol: None,
                        });
                    }
                } else if let Some(k) = k.strip_suffix("_TOKEN") {
                    let v = v.to_str().ok_or_else(error_env_not_unicode_redacted)?;
                    let token = Some(v.to_owned());
                    if let Some(registries_config_value) = self.registries.get_mut(k) {
                        registries_config_value.token = token;
                    } else {
                        self.registries.insert(k.to_owned(), RegistriesConfigValue {
                            index: None,
                            token,
                            credential_provider: None,
                            min_publish_age: None,
                            protocol: None,
                        });
                    }
                } else if let Some(k) = k.strip_suffix("_CREDENTIAL_PROVIDER") {
                    let credential_provider = Some(
                        CredentialProvider::from_string(k, definition().as_ref())
                            .context("invalid length 0, expected at least one element")?,
                    );
                    if let Some(registries_config_value) = self.registries.get_mut(k) {
                        registries_config_value.credential_provider = credential_provider;
                    } else {
                        self.registries.insert(k.to_owned(), RegistriesConfigValue {
                            index: None,
                            token: None,
                            credential_provider,
                            min_publish_age: None,
                            protocol: None,
                        });
                    }
                } else if k == "MIN_PUBLISH_AGE" {
                    let v = v.to_str().ok_or_else(error_env_not_unicode)?;
                    let min_publish_age = Some(v.to_owned());
                    if let Some(registries_config_value) = self.registries.get_mut(k) {
                        registries_config_value.min_publish_age = min_publish_age;
                    } else {
                        self.registries.insert(k.to_owned(), RegistriesConfigValue {
                            index: None,
                            token: None,
                            credential_provider: None,
                            min_publish_age,
                            protocol: None,
                        });
                    }
                } else if k == "CRATES_IO_PROTOCOL" {
                    let k = "crates-io";
                    let v = v.to_str().ok_or_else(error_env_not_unicode)?;
                    let protocol = Some(v.to_owned().parse()?);
                    if let Some(registries_config_value) = self.registries.get_mut(k) {
                        registries_config_value.protocol = protocol;
                    } else {
                        self.registries.insert(k.to_owned(), RegistriesConfigValue {
                            index: None,
                            token: None,
                            credential_provider: None,
                            min_publish_age: None,
                            protocol,
                        });
                    }
                }
            }
        }

        // For self.target, we handle it in de::Config::resolve_target.

        self.build.apply_env(cx)?;
        self.doc.apply_env(cx)?;
        self.future_incompat_report.apply_env(cx)?;
        self.cargo_new.apply_env(cx)?;
        self.http.apply_env(cx)?;
        self.net.apply_env(cx)?;
        self.registry.apply_env(cx)?;
        self.term.apply_env(cx)?;
        Ok(())
    }
}

impl BuildConfig {
    fn apply_env(&mut self, cx: &ResolveContext) -> Result<()> {
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#buildjobs
        if let Some(jobs) = cx.env_parse("CARGO_BUILD_JOBS")? {
            self.jobs = Some(jobs.val);
        }

        // The following priorities are not documented, but at as of cargo
        // 1.63.0-nightly (2022-05-31), `RUSTC*` are preferred over `CARGO_BUILD_RUSTC*`.
        // 1. RUSTC
        // 2. build.rustc (CARGO_BUILD_RUSTC)
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#buildrustc
        // See also https://github.com/taiki-e/cargo-llvm-cov/pull/180#discussion_r887904341.
        if let Some(rustc) = cx.env("RUSTC")? {
            self.rustc = Some(ConfigRootRelativeProgramPath(rustc));
        } else if let Some(rustc) = cx.env("CARGO_BUILD_RUSTC")? {
            self.rustc = Some(ConfigRootRelativeProgramPath(rustc));
        }
        // 1. RUSTC_WRAPPER
        // 2. build.rustc-wrapper (CARGO_BUILD_RUSTC_WRAPPER)
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#buildrustc-wrapper
        // Setting this to an empty string instructs cargo to not use a wrapper.
        // https://doc.rust-lang.org/cargo/reference/environment-variables.html#environment-variables-cargo-reads
        if let Some(rustc_wrapper) = cx.env("RUSTC_WRAPPER")? {
            if rustc_wrapper.val.is_empty() {
                self.rustc_wrapper = None;
            } else {
                self.rustc_wrapper = Some(ConfigRootRelativeProgramPath(rustc_wrapper));
            }
        } else if let Some(rustc_wrapper) = cx.env("CARGO_BUILD_RUSTC_WRAPPER")? {
            if rustc_wrapper.val.is_empty() {
                self.rustc_wrapper = None;
            } else {
                self.rustc_wrapper = Some(ConfigRootRelativeProgramPath(rustc_wrapper));
            }
        }
        // 1. RUSTC_WORKSPACE_WRAPPER
        // 2. build.rustc-workspace-wrapper (CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER)
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#buildrustc-workspace-wrapper
        // Setting this to an empty string instructs cargo to not use a wrapper.
        // https://doc.rust-lang.org/cargo/reference/environment-variables.html#environment-variables-cargo-reads
        if let Some(rustc_workspace_wrapper) = cx.env("RUSTC_WORKSPACE_WRAPPER")? {
            if rustc_workspace_wrapper.val.is_empty() {
                self.rustc_workspace_wrapper = None;
            } else {
                self.rustc_workspace_wrapper =
                    Some(ConfigRootRelativeProgramPath(rustc_workspace_wrapper));
            }
        } else if let Some(rustc_workspace_wrapper) =
            cx.env("CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER")?
        {
            if rustc_workspace_wrapper.val.is_empty() {
                self.rustc_workspace_wrapper = None;
            } else {
                self.rustc_workspace_wrapper =
                    Some(ConfigRootRelativeProgramPath(rustc_workspace_wrapper));
            }
        }
        // 1. RUSTDOC
        // 2. build.rustdoc (CARGO_BUILD_RUSTDOC)
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#buildrustdoc
        if let Some(rustdoc) = cx.env("RUSTDOC")? {
            self.rustdoc = Some(ConfigRootRelativeProgramPath(rustdoc));
        } else if let Some(rustdoc) = cx.env("CARGO_BUILD_RUSTDOC")? {
            self.rustdoc = Some(ConfigRootRelativeProgramPath(rustdoc));
        }

        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#buildtarget
        if let Some(target) = cx.env("CARGO_BUILD_TARGET")? {
            self.target = Some(StringOrArray::String(target));
        }

        // The following priorities are not documented, but at as of cargo
        // 1.68.0-nightly (2022-12-23), `CARGO_*` are preferred over `CARGO_BUILD_*`.
        // 1. CARGO_TARGET_DIR
        // 2. CARGO_BUILD_TARGET_DIR
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#buildtarget
        if let Some(target_dir) = cx.env("CARGO_TARGET_DIR")? {
            self.target_dir = Some(ConfigRootRelativePath(target_dir));
        } else if let Some(target_dir) = cx.env("CARGO_BUILD_TARGET_DIR")? {
            self.target_dir = Some(ConfigRootRelativePath(target_dir));
        }

        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#buildbuild-dir
        if let Some(build_dir) = cx.env("CARGO_BUILD_BUILD_DIR")? {
            self.build_dir = Some(ConfigRootRelativePathTemplate(build_dir));
        }

        // 1. CARGO_ENCODED_RUSTFLAGS
        // 2. RUSTFLAGS
        // 3. target.<triple>.rustflags (CARGO_TARGET_<triple>_RUSTFLAGS) and target.<cfg>.rustflags
        // 4. build.rustflags (CARGO_BUILD_RUSTFLAGS)
        // For 3, we handle it in de::Config::resolve_target.
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#buildrustflags
        self.override_target_rustflags = false;
        if let Some(rustflags) = cx.env("CARGO_ENCODED_RUSTFLAGS")? {
            self.rustflags = Some(Flags::from_encoded(&rustflags));
            self.override_target_rustflags = true;
        } else if let Some(rustflags) = cx.env("RUSTFLAGS")? {
            self.rustflags =
                Some(Flags::from_space_separated(&rustflags.val, rustflags.definition.as_ref()));
            self.override_target_rustflags = true;
        } else if let Some(rustflags) = cx.env("CARGO_BUILD_RUSTFLAGS")? {
            self.rustflags =
                Some(Flags::from_space_separated(&rustflags.val, rustflags.definition.as_ref()));
        }
        // 1. CARGO_ENCODED_RUSTDOCFLAGS
        // 2. RUSTDOCFLAGS
        // 3. target.<triple>.rustdocflags (CARGO_TARGET_<triple>_RUSTDOCFLAGS)
        //    and target.<cfg>.rustdocflags
        // 4. build.rustdocflags (CARGO_BUILD_RUSTDOCFLAGS)
        // For 3, we handle it in de::Config::resolve_target.
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#buildrustdocflags
        self.override_target_rustdocflags = false;
        if let Some(rustdocflags) = cx.env("CARGO_ENCODED_RUSTDOCFLAGS")? {
            self.rustdocflags = Some(Flags::from_encoded(&rustdocflags));
            self.override_target_rustdocflags = true;
        } else if let Some(rustdocflags) = cx.env("RUSTDOCFLAGS")? {
            self.rustdocflags = Some(Flags::from_space_separated(
                &rustdocflags.val,
                rustdocflags.definition.as_ref(),
            ));
            self.override_target_rustdocflags = true;
        } else if let Some(rustdocflags) = cx.env("CARGO_BUILD_RUSTDOCFLAGS")? {
            self.rustdocflags = Some(Flags::from_space_separated(
                &rustdocflags.val,
                rustdocflags.definition.as_ref(),
            ));
        }

        // The following priorities are not documented, but at as of cargo
        // 1.68.0-nightly (2022-12-23), `CARGO_*` are preferred over `CARGO_BUILD_*`.
        // 1. CARGO_INCREMENTAL
        // 2. CARGO_BUILD_INCREMENTAL
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#buildincremental
        if let Some(incremental) = cx.env("CARGO_INCREMENTAL")? {
            // As of cargo 1.68.0-nightly (2022-12-23), cargo handles invalid value like 0.
            self.incremental = Some(incremental.val == "1");
        } else if let Some(incremental) = cx.env_parse("CARGO_BUILD_INCREMENTAL")? {
            self.incremental = Some(incremental.val);
        }

        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#builddep-info-basedir
        if let Some(dep_info_basedir) = cx.env("CARGO_BUILD_DEP_INFO_BASEDIR")? {
            self.dep_info_basedir = Some(ConfigRootRelativePath(dep_info_basedir));
        }

        Ok(())
    }
}

impl DocConfig {
    fn apply_env(&mut self, cx: &ResolveContext) -> Result<()> {
        // https://github.com/rust-lang/cargo/blob/0.100.0/src/util/open.rs
        if let Some(browser) = cx.env("CARGO_DOC_BROWSER")? {
            self.browser = Some(
                PathAndArgs::from_string(&browser.val, browser.definition.as_ref())
                    .context("invalid length 0, expected at least one element")?,
            );
        }
        Ok(())
    }
}

impl FutureIncompatReportConfig {
    fn apply_env(&mut self, cx: &ResolveContext) -> Result<()> {
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#future-incompat-reportfrequency
        if let Some(frequency) = cx.env_parse("CARGO_FUTURE_INCOMPAT_REPORT_FREQUENCY")? {
            self.frequency = Some(frequency.val);
        }
        Ok(())
    }
}

impl CargoNewConfig {
    fn apply_env(&mut self, cx: &ResolveContext) -> Result<()> {
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#cargo-newvcs
        if let Some(vcs) = cx.env_parse("CARGO_CARGO_NEW_VCS")? {
            self.vcs = Some(vcs.val);
        }
        Ok(())
    }
}

impl HttpConfig {
    fn apply_env(&mut self, cx: &ResolveContext) -> Result<()> {
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#httpdebug
        if let Some(debug) = cx.env_parse("CARGO_HTTP_DEBUG")? {
            self.debug = Some(debug.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#httpproxy
        // TODO:
        // > CARGO_HTTP_PROXY or HTTPS_PROXY or https_proxy or http_proxy
        if let Some(proxy) = cx.env("CARGO_HTTP_PROXY")? {
            self.proxy = Some(proxy.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#httptimeout
        if let Some(timeout) = cx.env_parse("CARGO_HTTP_TIMEOUT")? {
            self.timeout = Some(timeout.val);
        } else if self.timeout.is_none() {
            // Cargo ignores an invalid timeout.
            // https://github.com/rust-lang/cargo/blob/0.100.0/src/util/network/http.rs#L300
            self.timeout = cx.env_parse::<u64>("HTTP_TIMEOUT").ok().flatten().map(|v| v.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#httpcainfo
        if let Some(cainfo) = cx.env("CARGO_HTTP_CAINFO")? {
            self.cainfo = Some(ConfigRootRelativePath(cainfo));
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#httpcheck-revoke
        if let Some(check_revoke) = cx.env_parse("CARGO_HTTP_CHECK_REVOKE")? {
            self.check_revoke = Some(check_revoke.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#httplow-speed-limit
        if let Some(low_speed_limit) = cx.env_parse("CARGO_HTTP_LOW_SPEED_LIMIT")? {
            self.low_speed_limit = Some(low_speed_limit.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#httpmultiplexing
        if let Some(multiplexing) = cx.env_parse("CARGO_HTTP_MULTIPLEXING")? {
            self.multiplexing = Some(multiplexing.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#httpuser-agent
        if let Some(user_agent) = cx.env("CARGO_HTTP_USER_AGENT")? {
            self.user_agent = Some(user_agent.val);
        }
        Ok(())
    }
}

impl NetConfig {
    fn apply_env(&mut self, cx: &ResolveContext) -> Result<()> {
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#netretry
        if let Some(retry) = cx.env_parse("CARGO_NET_RETRY")? {
            self.retry = Some(retry.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#netgit-fetch-with-cli
        if let Some(git_fetch_with_cli) = cx.env_parse("CARGO_NET_GIT_FETCH_WITH_CLI")? {
            self.git_fetch_with_cli = Some(git_fetch_with_cli.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#netoffline
        if let Some(offline) = cx.env_parse("CARGO_NET_OFFLINE")? {
            self.offline = Some(offline.val);
        }
        Ok(())
    }
}

impl RegistryConfig {
    fn apply_env(&mut self, cx: &ResolveContext) -> Result<()> {
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#registrydefault
        if let Some(default) = cx.env("CARGO_REGISTRY_DEFAULT")? {
            self.default = Some(default.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#registrycredential-provider
        if let Some(credential_provider) = cx.env("CARGO_REGISTRY_CREDENTIAL_PROVIDER")? {
            self.credential_provider = Some(CredentialProvider::from_string(
                &credential_provider.val,
                credential_provider.definition.as_ref(),
            )?);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#registrytoken
        if let Some(token) = cx.env_redacted("CARGO_REGISTRY_TOKEN")? {
            self.token = Some(token.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#registryglobal-credential-providers
        if let Some(global_credential_providers) =
            cx.env("CARGO_REGISTRY_GLOBAL_CREDENTIAL_PROVIDERS")?
        {
            self.global_credential_providers = GlobalCredentialProviders::from_list(
                split_space_separated(&global_credential_providers.val),
                global_credential_providers.definition.as_ref(),
            )?;
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#registryglobal-min-publish-age
        if let Some(global_min_publish_age) = cx.env("CARGO_REGISTRY_GLOBAL_MIN_PUBLISH_AGE")? {
            self.global_min_publish_age = Some(global_min_publish_age.val);
        }
        Ok(())
    }
}

impl TermConfig {
    fn apply_env(&mut self, cx: &ResolveContext) -> Result<()> {
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#termquiet
        if let Some(quiet) = cx.env_parse("CARGO_TERM_QUIET")? {
            self.quiet = Some(quiet.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#termverbose
        if let Some(verbose) = cx.env_parse("CARGO_TERM_VERBOSE")? {
            self.verbose = Some(verbose.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#termcolor
        if let Some(color) = cx.env_parse("CARGO_TERM_COLOR")? {
            self.color = Some(color.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#termhyperlinks
        if let Some(hyperlinks) = cx.env_parse("CARGO_TERM_HYPERLINKS")? {
            self.hyperlinks = Some(hyperlinks.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#termunicode
        if let Some(unicode) = cx.env_parse("CARGO_TERM_UNICODE")? {
            self.unicode = Some(unicode.val);
        }
        self.progress.apply_env(cx)?;
        Ok(())
    }
}

impl ProgressConfig {
    fn apply_env(&mut self, cx: &ResolveContext) -> Result<()> {
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#termprogresswhen
        if let Some(when) = cx.env_parse("CARGO_TERM_PROGRESS_WHEN")? {
            self.when = Some(when.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#termprogresswidth
        if let Some(width) = cx.env_parse("CARGO_TERM_PROGRESS_WIDTH")? {
            self.width = Some(width.val);
        }
        // https://doc.rust-lang.org/nightly/cargo/reference/config.html#termprogressterm-integration
        if let Some(term_integration) = cx.env_parse("CARGO_TERM_PROGRESS_TERM_INTEGRATION")? {
            self.term_integration = Some(term_integration.val);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use alloc::borrow::ToOwned as _;

    use crate::{ResolveOptions, de::ConfigRootRelativeProgramPath, value::Value};

    #[test]
    fn empty_string_wrapper_envs() {
        let env_list = [("RUSTC_WRAPPER", ""), ("RUSTC_WORKSPACE_WRAPPER", "")];
        let mut config = crate::de::BuildConfig::default();
        let cx = &ResolveOptions::default().env(env_list).into_context().unwrap();
        config.rustc_wrapper = Some(ConfigRootRelativeProgramPath(Value {
            val: "rustc_wrapper".to_owned(),
            definition: None,
        }));
        config.rustc_workspace_wrapper = Some(ConfigRootRelativeProgramPath(Value {
            val: "rustc_workspace_wrapper".to_owned(),
            definition: None,
        }));
        config.apply_env(cx).unwrap();
        assert!(config.rustc_wrapper.is_none());
        assert!(config.rustc_workspace_wrapper.is_none());
    }
}
