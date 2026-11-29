use super::*;
use crate::testutil::TempDir;
use std::sync::Mutex;

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn with_root<T>(run: impl FnOnce(&Path) -> T) -> T {
    let _guard = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = TempDir::new("computer-use");
    publish_root(dir.path());
    if let Ok(mut snapshot) = remote_snapshot_slot().lock() {
        *snapshot = None;
    }
    let result = run(dir.path());
    stop_daemon();
    if let Ok(mut snapshot) = remote_snapshot_slot().lock() {
        *snapshot = None;
    }
    result
}

#[test]
fn disabled_by_default_and_not_ready() {
    with_root(|_| {
        let status = status();
        assert!(!status.enabled);
        assert!(!status.allow_remote_computer_use);
        assert!(!status.ready);
        assert!(!can_inject(ComputerUseOrigin::LocalAgentMode));
    });
}

#[test]
fn remote_stays_gated_when_local_is_enabled() {
    with_root(|_| {
        let mut state = PersistedState {
            enabled: true,
            allow_remote_computer_use: false,
        };
        save_state(&state).expect("save");
        assert!(injection_allowed(ComputerUseOrigin::LocalAgentMode));
        assert!(!injection_allowed(ComputerUseOrigin::RemoteAgentMode));

        state.allow_remote_computer_use = true;
        save_state(&state).expect("save");
        assert!(injection_allowed(ComputerUseOrigin::RemoteAgentMode));
    });
}

#[test]
fn apply_to_plan_is_noop_when_disabled() {
    with_root(|_| {
        let mut plan = LaunchPlan {
            project_id: String::new(),
            runtime_id: crate::agents::AGENT_CLAUDE_CODE.to_string(),
            runtime_name: "Claude Code".to_string(),
            runtime_version: None,
            executable: PathBuf::from("/usr/bin/true"),
            args: vec!["--print".to_string()],
            auto_mode: false,
            working_directory: PathBuf::from("/tmp"),
            forward_environment: Vec::new(),
            config_home: None,
            gateway_environment: Vec::new(),
            plugin_environment: Vec::new(),
            plugin_mcp_config: None,
        };
        let before = plan.args.clone();
        apply_to_plan(&mut plan, ComputerUseOrigin::LocalAgentMode);
        assert_eq!(plan.args, before);
        assert!(plan.plugin_mcp_config.is_none());
    });
}

#[test]
fn strip_mcp_args_removes_claude_and_codex_mcp_flags() {
    let mut args = vec![
        "--print".to_string(),
        "--mcp-config".to_string(),
        "/tmp/x.json".to_string(),
        "--allowedTools".to_string(),
        "mcp__x".to_string(),
        "-c".to_string(),
        "mcp_servers.x.command=\"npx\"".to_string(),
        "-c".to_string(),
        "model=\"gpt\"".to_string(),
    ];
    strip_mcp_args(&mut args);
    assert_eq!(
        args,
        vec![
            "--print".to_string(),
            "-c".to_string(),
            "model=\"gpt\"".to_string(),
        ]
    );
}

#[test]
fn remote_status_requires_the_separate_remote_opt_in_and_hides_driver_path() {
    with_root(|_| {
        save_state(&PersistedState {
            enabled: true,
            allow_remote_computer_use: false,
        })
        .expect("save");
        let status = remote_status();
        assert!(!status.ready);
        assert_eq!(
            status.reason.as_deref(),
            Some("Remote computer control is turned off on this desktop.")
        );
        let encoded = serde_json::to_value(status).expect("serialize status");
        assert!(encoded.get("driverPath").is_none());
    });
}

#[test]
fn remote_snapshot_encoding_is_bounded_for_the_relay_frame() {
    let image = image::RgbImage::from_fn(1920, 1080, |x, y| {
        image::Rgb([
            ((x * 13 + y * 7) % 255) as u8,
            ((x * 3 + y * 17) % 255) as u8,
            ((x * 19 + y * 5) % 255) as u8,
        ])
    });
    let image = image::DynamicImage::ImageRgb8(image);
    let (jpeg, width, height) = encode_remote_snapshot(&image).expect("encode snapshot");
    assert!(jpeg.len() <= MAX_REMOTE_SNAPSHOT_JPEG_BYTES);
    assert!(width <= 1280);
    assert!(height <= 1280);
    let base64_len = base64::engine::general_purpose::STANDARD.encode(jpeg).len();
    assert!(base64_len + 1024 < crate::remote::protocol::MAX_MESSAGE_BYTES);
}

#[test]
fn remote_snapshot_coordinates_map_to_native_desktop_pixels() {
    with_root(|_| {
        *remote_snapshot_slot().lock().expect("snapshot slot") = Some(RemoteSnapshotGeometry {
            id: "snap_test".into(),
            image_width: 100,
            image_height: 50,
            desktop_width: 200,
            desktop_height: 100,
            captured_at: Instant::now(),
        });
        assert_eq!(
            map_remote_snapshot_point("snap_test", 25.0, 10.0).expect("map point"),
            (50.0, 20.0)
        );
        assert_eq!(
            map_remote_snapshot_point("snap_other", 25.0, 10.0),
            Err(RemoteComputerError::StaleSnapshot)
        );
        assert_eq!(
            map_remote_snapshot_point("snap_test", 100.0, 10.0),
            Err(RemoteComputerError::InvalidInput)
        );
    });
}

#[test]
fn remote_keyboard_allowlist_stays_narrow() {
    for key in ["a", "7", "return", "escape", "pageup", "f12"] {
        assert!(allowed_remote_key(key));
    }
    for key in ["volume_up", "media_play", "cmd+c", ""] {
        assert!(!allowed_remote_key(key));
    }
    for modifier in ["cmd", "shift", "option", "ctrl"] {
        assert!(allowed_remote_modifier(modifier));
    }
    assert!(!allowed_remote_modifier("fn"));
}
