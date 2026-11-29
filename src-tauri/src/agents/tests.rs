use super::*;

fn manifest_of(agent_id: &str) -> &'static AgentManifest {
    manifest(agent_id).expect("a known agent")
}

fn override_of(agent_id: &str) -> AgentOverride {
    AgentOverride {
        agent_id: agent_id.to_string(),
        ..Default::default()
    }
}

#[test]
fn every_requested_agent_has_exactly_one_manifest() {
    let ids: Vec<&str> = manifests().iter().map(|entry| entry.id).collect();

    assert_eq!(
        ids,
        vec![
            AGENT_CLAUDE_CODE,
            AGENT_CODEX_CLI,
            AGENT_GEMINI_CLI,
            AGENT_OPENCODE,
            AGENT_CURSOR_CLI,
            AGENT_KIMI_CLI,
            AGENT_GROK_BUILD,
            AGENT_ANTIGRAVITY,
            AGENT_FACTORY_DROID,
            AGENT_COPILOT_CLI,
            AGENT_QWEN_CODE,
            AGENT_WINDSURF,
            AGENT_AMAZON_Q,
            AGENT_AIDER,
            AGENT_CRUSH,
            AGENT_AMP,
            AGENT_GOOSE,
            AGENT_CUSTOM,
            AGENT_TERMINAL,
        ]
    );

    let mut seen = std::collections::BTreeSet::new();
    for entry in manifests() {
        assert!(seen.insert(entry.id), "`{}` is declared twice", entry.id);
        assert!(
            ICON_KEYS.contains(&entry.icon_key),
            "`{}` names an icon the renderer cannot draw",
            entry.id
        );
        assert!(adapter(entry.id).is_some(), "`{}` has no adapter", entry.id);
    }
}

#[test]
fn auxiliary_discovery_is_limited_to_recognized_coding_agent_clis() {
    let manifest_executables: std::collections::BTreeSet<&str> = manifests()
        .iter()
        .flat_map(|manifest| manifest.executables.iter().copied())
        .collect();
    let known: std::collections::BTreeSet<&str> = KNOWN_DISCOVERED_CLIS
        .iter()
        .map(|(name, _, _)| *name)
        .collect();

    assert_eq!(known.len(), KNOWN_DISCOVERED_CLIS.len());
    assert!(known.is_disjoint(&manifest_executables));
    assert!(!known.contains("2to3"));
    assert!(!known.contains("alias"));
}

/// The honesty rule, stated as a test: an agent whose invocation could not be
/// confirmed claims no capability, no sign-in method and no sign-in probe, and
/// says why in words a user can act on.
#[test]
fn an_unverified_agent_claims_nothing() {
    for entry in manifests() {
        if entry.confidence != InvocationConfidence::Unverified {
            continue;
        }
        assert_eq!(
            entry.capabilities,
            AgentCapabilities::default(),
            "`{}` is unverified but claims capabilities",
            entry.id
        );
        assert_eq!(entry.authentication_method, AuthenticationMethod::Unknown);
        assert!(entry.auth_probe.is_none());
        assert!(
            entry.note.is_some(),
            "`{}` is unverified without saying why",
            entry.id
        );
    }
}

/// Only CLIs with a concrete adapter may claim more than "it runs in a terminal
/// pane". Every flag is a promise made in code — model flags, stream parsing,
/// or one of plugins.rs's per-runtime MCP config adapters.
#[test]
fn only_verified_clis_claim_more_than_a_terminal() {
    for entry in manifests() {
        let beyond_terminal = entry.capabilities.headless
            || entry.capabilities.structured_output
            || entry.capabilities.session_resume
            || entry.capabilities.model_selection
            || entry.capabilities.mcp
            || entry.capabilities.approval_handling
            || entry.capabilities.usage_reporting;
        if beyond_terminal {
            assert!(
                matches!(
                    entry.id,
                    AGENT_CLAUDE_CODE
                        | AGENT_CODEX_CLI
                        | AGENT_GEMINI_CLI
                        | AGENT_OPENCODE
                        | AGENT_KIMI_CLI
                ),
                "`{}` claims a capability FlagForge AI does not exercise",
                entry.id
            );
        }
    }
}

/// Every structured claim has a native adapter. Claude uses the resident pipe
/// flags; Codex and OpenCode use the provider-neutral per-turn runner.
#[test]
fn structured_output_is_claimed_only_where_it_is_implemented() {
    let claiming: Vec<&str> = manifests()
        .iter()
        .filter(|entry| entry.capabilities.structured_output)
        .map(|entry| entry.id)
        .collect();

    assert_eq!(
        claiming,
        vec![AGENT_CLAUDE_CODE, AGENT_CODEX_CLI, AGENT_OPENCODE]
    );
    assert!(crate::models::chat_launch_flags(AGENT_CLAUDE_CODE, false, None, None).is_ok());
    for entry in manifests() {
        if entry.id == AGENT_CLAUDE_CODE {
            continue;
        }
        assert!(
            crate::models::chat_launch_flags(entry.id, false, None, None).is_err(),
            "`{}` must not enter Claude's resident stream adapter",
            entry.id
        );
    }
}

#[test]
fn no_manifest_invents_an_install_command_or_an_endpoint() {
    for entry in manifests() {
        let text = format!(
            "{} {} {}",
            entry.documentation_url,
            entry.login_command.unwrap_or_default(),
            entry.note.unwrap_or_default()
        );
        for invented in [
            "npm install",
            "npm i -g",
            "brew install",
            "curl ",
            "pip install",
            "api.",
            "/v1/",
        ] {
            assert!(
                !text.contains(invented),
                "`{}` ships an install command or endpoint FlagForge AI cannot stand behind: {invented}",
                entry.id
            );
        }
        // A sign-in command is the vendor's own, and only where one exists.
        if let Some(command) = entry.login_command {
            assert!(
                entry.auth_probe.is_some(),
                "`{}` shows a sign-in command it never verifies",
                entry.id
            );
            assert!(!command.contains(['&', '|', ';', '`']));
        }
    }
}

/* --- override validation ------------------------------------------------- */

#[test]
fn an_override_for_an_unknown_agent_is_refused() {
    let refused = validate_override(&override_of("not-an-agent"));

    assert!(refused.is_err());
}

#[test]
fn a_relative_or_missing_executable_is_refused() {
    for path in ["bin/claude", "claude", "/nowhere/at/all/claude"] {
        let refused = validate_override(&AgentOverride {
            executable_path: Some(path.to_string()),
            ..override_of(AGENT_CUSTOM)
        });

        assert!(refused.is_err(), "`{path}` was accepted");
    }
}

/// A directory is not a program, however executable its bit looks.
#[test]
fn a_directory_is_not_an_executable() {
    let refused = validate_override(&AgentOverride {
        executable_path: Some("/usr".to_string()),
        ..override_of(AGENT_CUSTOM)
    });

    assert!(refused.is_err());
}

#[test]
fn a_real_executable_is_accepted_and_canonicalized() {
    let Some(shell) = login_shell() else {
        return; // No shell on this machine; nothing to assert against.
    };

    let accepted = validate_override(&AgentOverride {
        executable_path: Some(shell.to_string_lossy().into_owned()),
        ..override_of(AGENT_CUSTOM)
    })
    .expect("a real executable");

    assert!(PathBuf::from(accepted.executable_path.unwrap()).is_absolute());
}

/// The one rule an argument list cannot break: no user override may remove an
/// agent's own permission prompts.
#[test]
fn an_argument_that_bypasses_permissions_is_refused() {
    for flag in DENIED_LAUNCH_FLAGS {
        let refused = validate_override(&AgentOverride {
            args: vec![flag.to_string()],
            ..override_of(AGENT_CUSTOM)
        });

        assert!(refused.is_err(), "`{flag}` was accepted as an argument");
    }
    // Case is not a way around it.
    assert!(validate_override(&AgentOverride {
        args: vec!["--YOLO".to_string()],
        ..override_of(AGENT_CUSTOM)
    })
    .is_err());
}

#[test]
fn arguments_are_bounded_and_free_of_control_characters() {
    assert!(validate_override(&AgentOverride {
        args: vec!["x".to_string(); MAX_ARGS + 1],
        ..override_of(AGENT_CUSTOM)
    })
    .is_err());

    assert!(validate_override(&AgentOverride {
        args: vec!["a".repeat(MAX_ARG_CHARS + 1)],
        ..override_of(AGENT_CUSTOM)
    })
    .is_err());

    assert!(validate_override(&AgentOverride {
        args: vec!["--model\nrm -rf /".to_string()],
        ..override_of(AGENT_CUSTOM)
    })
    .is_err());

    // Blank entries are dropped rather than passed as empty arguments.
    let accepted = validate_override(&AgentOverride {
        args: vec!["  ".to_string(), " --search ".to_string()],
        ..override_of(AGENT_CUSTOM)
    })
    .expect("a usable argument list");
    assert_eq!(accepted.args, vec!["--search".to_string()]);
}

/// Environment forwarding is a custom-agent feature. A built-in CLI signs in
/// its own way and FlagForge AI does not put a key anywhere near it.
#[test]
fn only_a_custom_agent_forwards_environment_variables() {
    let refused = validate_override(&AgentOverride {
        environment_names: vec!["ANTHROPIC_API_KEY".to_string()],
        ..override_of(AGENT_CLAUDE_CODE)
    });

    assert!(refused.is_err());

    let accepted = validate_override(&AgentOverride {
        environment_names: vec!["MY_TOKEN".to_string()],
        ..override_of(AGENT_CUSTOM)
    })
    .expect("a custom agent may forward a variable");
    assert_eq!(accepted.environment_names, vec!["MY_TOKEN".to_string()]);
}

#[test]
fn an_environment_entry_must_be_a_bare_variable_name() {
    for name in [
        "MY_TOKEN=secret",
        "my_token",
        "MY TOKEN",
        "1TOKEN",
        "PROOFSTACK_PORT",
        "TOKEN;echo",
    ] {
        let refused = validate_override(&AgentOverride {
            environment_names: vec![name.to_string()],
            ..override_of(AGENT_CUSTOM)
        });

        assert!(refused.is_err(), "`{name}` was accepted as a variable name");
    }
}

/// An override holds names, never values. Serialized, it must contain nothing
/// that looks like a secret even when the variable it names holds one.
#[test]
fn a_stored_override_never_carries_a_value() {
    let stored = validate_override(&AgentOverride {
        environment_names: vec!["MY_TOKEN".to_string(), "OPENAI_API_KEY".to_string()],
        ..override_of(AGENT_CUSTOM)
    })
    .expect("names are allowed");

    let json = serde_json::to_string(&stored).unwrap();
    assert!(json.contains("MY_TOKEN"));
    assert!(!json.contains('='));
    assert!(!json.contains("sk-"));
}

#[test]
fn only_a_custom_agent_can_be_renamed_and_only_to_a_known_icon() {
    assert!(validate_override(&AgentOverride {
        display_name: Some("My Claude".to_string()),
        ..override_of(AGENT_CLAUDE_CODE)
    })
    .is_err());

    assert!(validate_override(&AgentOverride {
        icon_key: Some("skull".to_string()),
        ..override_of(AGENT_CUSTOM)
    })
    .is_err());

    let accepted = validate_override(&AgentOverride {
        display_name: Some("  Internal agent  ".to_string()),
        icon_key: Some("custom".to_string()),
        ..override_of(AGENT_CUSTOM)
    })
    .expect("a custom agent may be named");
    assert_eq!(accepted.display_name.as_deref(), Some("Internal agent"));
}

/// Every agent runs inside the selected project. The only choice is which
/// directory *inside* it, and nothing may climb out.
#[test]
fn a_working_directory_can_never_escape_the_project() {
    for relative in ["../..", "/etc", "/", "packages/../../etc", "./secrets"] {
        let refused = validate_override(&AgentOverride {
            working_directory: WorkingDirectoryMode::Subdirectory(relative.to_string()),
            ..override_of(AGENT_CUSTOM)
        });

        assert!(refused.is_err(), "`{relative}` escaped the project");
    }

    let accepted = validate_override(&AgentOverride {
        working_directory: WorkingDirectoryMode::Subdirectory("apps/web/".to_string()),
        ..override_of(AGENT_CUSTOM)
    })
    .expect("a subdirectory of the project");
    assert_eq!(
        accepted.working_directory,
        WorkingDirectoryMode::Subdirectory("apps/web".to_string())
    );

    // An empty subdirectory is the project root, not an error.
    let accepted = validate_override(&AgentOverride {
        working_directory: WorkingDirectoryMode::Subdirectory("   ".to_string()),
        ..override_of(AGENT_CUSTOM)
    })
    .expect("blank means the project root");
    assert_eq!(
        accepted.working_directory,
        WorkingDirectoryMode::ProjectRoot
    );
}

/* --- adapters ------------------------------------------------------------ */

/// A custom agent is never resolved from `PATH`: it runs what the user named
/// and nothing else, so an unconfigured one is simply not installed.
#[test]
fn a_custom_agent_resolves_only_from_its_configuration() {
    let adapter = adapter(AGENT_CUSTOM).expect("a known agent");

    assert_eq!(adapter.resolve_executable(None), None);
    assert_eq!(
        adapter.resolve_executable(Some(&override_of(AGENT_CUSTOM))),
        None
    );
}

#[test]
fn an_agent_with_no_confirmed_name_resolves_to_nothing() {
    for agent_id in [AGENT_ANTIGRAVITY, AGENT_WINDSURF] {
        let adapter = adapter(agent_id).expect("a known agent");

        assert_eq!(adapter.resolve_executable(None), None);
    }
}

#[test]
fn coding_providers_expose_only_safe_auto_presets() {
    set_auto_permissions(true);
    assert_eq!(
        auto_launch_args(AGENT_CLAUDE_CODE),
        vec!["--permission-mode", "auto"]
    );
    for agent_id in [
        AGENT_CODEX_CLI,
        AGENT_GEMINI_CLI,
        AGENT_OPENCODE,
        AGENT_CURSOR_CLI,
        AGENT_KIMI_CLI,
        AGENT_GROK_BUILD,
        AGENT_FACTORY_DROID,
        AGENT_COPILOT_CLI,
        AGENT_QWEN_CODE,
        AGENT_AMAZON_Q,
        AGENT_AIDER,
        AGENT_CRUSH,
        AGENT_AMP,
    ] {
        assert!(
            auto_launch_args(agent_id).is_empty(),
            "{agent_id} exposes an approval-bypassing auto preset"
        );
    }

    set_auto_permissions(true);
    assert_eq!(
        auto_launch_environment(AGENT_GOOSE),
        vec![("GOOSE_MODE".to_string(), "auto".to_string())]
    );
}

#[test]
fn the_standard_terminal_resolves_to_the_users_own_login_shell() {
    let adapter = adapter(AGENT_TERMINAL).expect("a known agent");

    match std::env::var_os("SHELL").map(PathBuf::from) {
        Some(shell) if is_executable_file(&shell) => {
            assert_eq!(adapter.resolve_executable(None), Some(shell));
        }
        // A machine with no `SHELL` falls back to a real shell or to nothing.
        _ => {
            let resolved = adapter.resolve_executable(None);
            assert!(resolved.as_deref().is_none_or(is_executable_file));
        }
    }
}

#[test]
fn a_renamed_custom_agent_reports_its_own_name_and_icon() {
    let adapter = adapter(AGENT_CUSTOM).expect("a known agent");
    let user = AgentOverride {
        display_name: Some("Internal agent".to_string()),
        icon_key: Some("terminal".to_string()),
        ..override_of(AGENT_CUSTOM)
    };

    assert_eq!(adapter.display_name(Some(&user)), "Internal agent");
    assert_eq!(adapter.icon_key(Some(&user)), "terminal");
    assert_eq!(adapter.display_name(None), "Custom CLI");
    assert_eq!(adapter.icon_key(None), "custom");
}

/// The two sign-in readers, which are the only per-agent parsing in the crate.
#[test]
fn the_claude_adapter_reads_only_the_two_fields_it_needs() {
    let adapter = adapter(AGENT_CLAUDE_CODE).expect("a known agent");
    let output = |stdout: &str| CommandOutput {
        success: true,
        stdout: stdout.to_string(),
        stderr: String::new(),
    };

    let reading =
        adapter.read_authentication(&output(r#"{"loggedIn":true,"authMethod":"vertex"}"#));
    assert_eq!(reading.signed_in, Some(true));
    assert_eq!(reading.method_summary.as_deref(), Some("Google Vertex AI"));

    assert_eq!(
        adapter
            .read_authentication(&output(r#"{"loggedIn":false}"#))
            .signed_in,
        Some(false)
    );
    let unreadable = adapter.read_authentication(&output("not json"));
    assert_eq!(unreadable.signed_in, None);
    assert!(unreadable.check_failed);
}

#[test]
fn the_claude_adapter_treats_the_legacy_login_banner_as_signed_out() {
    let adapter = adapter(AGENT_CLAUDE_CODE).expect("a known agent");
    let reading = adapter.read_authentication(&CommandOutput {
        success: false,
        stdout: "not set, run /login or /provider\n0.38.0".to_string(),
        stderr: String::new(),
    });

    assert_eq!(reading.signed_in, Some(false));
    assert!(!reading.check_failed);
}

#[test]
fn the_codex_adapter_never_reads_not_logged_in_as_logged_in() {
    let adapter = adapter(AGENT_CODEX_CLI).expect("a known agent");
    let output = |stdout: &str| CommandOutput {
        success: true,
        stdout: stdout.to_string(),
        stderr: String::new(),
    };

    assert_eq!(
        adapter
            .read_authentication(&output("Not logged in"))
            .signed_in,
        Some(false)
    );
    let reading = adapter.read_authentication(&output("Logged in using an API key"));
    assert_eq!(reading.signed_in, Some(true));
    assert_eq!(reading.method_summary.as_deref(), Some("OpenAI API key"));
}

/// Every other adapter claims nothing about sign-in, whatever it is handed.
#[test]
fn the_generic_adapter_never_infers_a_sign_in_state() {
    let output = CommandOutput {
        success: true,
        stdout: "Logged in as somebody".to_string(),
        stderr: String::new(),
    };

    for entry in manifests() {
        if matches!(entry.id, AGENT_CLAUDE_CODE | AGENT_CODEX_CLI) {
            continue;
        }
        let reading = adapter(entry.id)
            .expect("a known agent")
            .read_authentication(&output);

        assert_eq!(
            reading,
            AuthReading::not_probed(),
            "`{}` inferred a sign-in state from output it cannot read",
            entry.id
        );
    }
}

/// Adding an agent must stay a manifest edit. If another agent ever needs a
/// sixth adapter, that is a decision worth making deliberately.
#[test]
fn nineteen_agents_are_covered_by_five_adapters() {
    assert_eq!(manifests().len(), 19);
    let manifest = manifest_of(AGENT_GEMINI_CLI);
    assert_eq!(manifest.kind, AgentKind::Cli);
    assert!(manifest.launch_args.is_empty());
}

/* --- third-party gateway overrides --------------------------------------- */

/// Only the one CLI whose vendor documents the `ANTHROPIC_*` gateway family
/// may claim a gateway mapping. FlagForge AI invents no variable names, exactly
/// as it invents no flags.
#[test]
fn only_a_documented_cli_has_a_gateway_mapping() {
    assert_eq!(agents_with_gateway(), vec![AGENT_CLAUDE_CODE]);

    for entry in manifests() {
        if let Some(env) = entry.gateway_env {
            assert_eq!(entry.id, AGENT_CLAUDE_CODE);
            assert_eq!(env.base_url_var, "ANTHROPIC_BASE_URL");
            assert_eq!(env.auth_token_var, "ANTHROPIC_AUTH_TOKEN");
            assert_eq!(env.model_var, "ANTHROPIC_MODEL");
        }
    }
}

#[test]
fn a_gateway_for_an_agent_without_one_is_refused() {
    for agent_id in [
        AGENT_OPENCODE,
        AGENT_CODEX_CLI,
        AGENT_CUSTOM,
        AGENT_TERMINAL,
    ] {
        let refused = validate_gateway(&GatewayOverride {
            agent_id: agent_id.to_string(),
            base_url: "https://agentrouter.org".to_string(),
            model: None,
        });

        assert!(
            refused.is_err(),
            "`{agent_id}` accepted a gateway nobody documented"
        );
    }
}

#[test]
fn a_gateway_url_is_bounded_and_shape_checked() {
    let ok = |base_url: &str| {
        validate_gateway(&GatewayOverride {
            agent_id: AGENT_CLAUDE_CODE.to_string(),
            base_url: base_url.to_string(),
            model: None,
        })
    };

    assert_eq!(
        ok("https://agentrouter.org").expect("a real URL").base_url,
        "https://agentrouter.org"
    );
    assert!(ok("https://agentrouter.org").is_ok());
    assert!(ok("http://localhost:8080").is_ok());
    assert!(ok("").is_err());
    assert!(ok("agentrouter.org").is_err());
    assert!(ok("https://").is_err());
    assert!(ok("https://agentrouter.org/oops path").is_err());
    assert!(ok(&format!(
        "https://x.org/{}",
        "a".repeat(MAX_GATEWAY_URL_CHARS + 1)
    ))
    .is_err());

    // A model is optional, trimmed, bounded and free of spaces.
    let accepted = validate_gateway(&GatewayOverride {
        agent_id: AGENT_CLAUDE_CODE.to_string(),
        base_url: "https://agentrouter.org".to_string(),
        model: Some("  claude-opus-4-8  ".to_string()),
    })
    .expect("a valid model");
    assert_eq!(accepted.model.as_deref(), Some("claude-opus-4-8"));

    assert!(validate_gateway(&GatewayOverride {
        agent_id: AGENT_CLAUDE_CODE.to_string(),
        base_url: "https://agentrouter.org".to_string(),
        model: Some("a".repeat(MAX_MODEL_CHARS + 1)),
    })
    .is_err());
    assert!(validate_gateway(&GatewayOverride {
        agent_id: AGENT_CLAUDE_CODE.to_string(),
        base_url: "https://agentrouter.org".to_string(),
        model: Some("claude opus".to_string()),
    })
    .is_err());
}

/// The keychain id is derived from the agent id, so editing the workspace file
/// cannot point an override at another provider's key.
#[test]
fn the_gateway_credential_id_is_derived_never_stored() {
    assert_eq!(
        gateway_credential_id(AGENT_CLAUDE_CODE),
        "gateway.claude-code"
    );
}

#[test]
fn the_resolved_launch_environment_carries_the_key_only_when_one_exists() {
    let gateway = GatewayOverride {
        agent_id: AGENT_CLAUDE_CODE.to_string(),
        base_url: "https://agentrouter.org".to_string(),
        model: Some("claude-opus-4-8".to_string()),
    };

    let with_key = resolve_gateway_launch(&gateway, Some("sk-secret".to_string()));
    assert!(with_key.configured);
    assert_eq!(
        with_key.environment,
        vec![
            (
                "ANTHROPIC_BASE_URL".to_string(),
                "https://agentrouter.org".to_string()
            ),
            ("ANTHROPIC_AUTH_TOKEN".to_string(), "sk-secret".to_string()),
            ("ANTHROPIC_MODEL".to_string(), "claude-opus-4-8".to_string()),
        ]
    );

    let without_key = resolve_gateway_launch(&gateway, None);
    assert!(without_key.configured, "the override still exists");
    assert!(
        without_key.environment.is_empty(),
        "no key must mean no injected variables"
    );
}

/// A gateway configured for an agent whose mapping vanished refuses to resolve
/// rather than inventing variables. Guards the manifest edit that removes one.
#[test]
fn a_gateway_for_an_agent_whose_mapping_is_gone_resolves_to_nothing() {
    let gateway = GatewayOverride {
        agent_id: AGENT_OPENCODE.to_string(),
        base_url: "https://agentrouter.org".to_string(),
        model: None,
    };

    let state = resolve_gateway_launch(&gateway, Some("sk-secret".to_string()));
    assert!(!state.configured);
    assert!(state.environment.is_empty());
}
