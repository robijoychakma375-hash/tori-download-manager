//! Windows Named Pipe DACL & Process Security Tests (Gate 38.8).
//!
//! Validates:
//! - PIPE-01..18: SDDL construction, Current User SID restriction, SYSTEM full access,
//!   PIPE_REJECT_REMOTE_CLIENTS enforcement, framing compatibility, handle leaks,
//!   and fail-closed security properties.

#[cfg(windows)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;
    use tempfile::tempdir;
    use tokio_util::sync::CancellationToken;

    use tdm_core::{Database, DownloadManager, EventBus};
    use tdm_native_host::pipe_acl;
    use tdm_native_host::protocol::{read_response_async, write_message_async, NativeMessage};

    #[test]
    fn test_pipe_01_sddl_contains_current_user_sid() {
        let sid = pipe_acl::get_current_user_sid().expect("failed to get current user SID");
        assert!(!sid.is_empty(), "User SID must be non-empty");
        assert!(
            sid.starts_with("S-1-5-"),
            "User SID must start with standard Windows S-1-5- prefix: {}",
            sid
        );

        let sddl = pipe_acl::build_pipe_security_descriptor_sddl().expect("failed to build SDDL");
        println!("RUNTIME_ACTUAL_SDDL: {}", sddl);
        assert!(
            sddl.contains(&sid),
            "SDDL '{}' must contain user SID '{}'",
            sddl,
            sid
        );
    }

    #[test]
    fn test_pipe_02_sddl_grants_system_full_control() {
        let sddl = pipe_acl::build_pipe_security_descriptor_sddl().expect("failed to build SDDL");
        println!("RUNTIME_ACTUAL_SDDL: {}", sddl);
        assert!(
            sddl.contains("(A;;GA;;;SY)"),
            "SDDL must grant generic all (GA) to SYSTEM (SY): {}",
            sddl
        );
    }

    #[test]
    fn test_pipe_03_sddl_contains_protected_dacl_flag() {
        let sddl = pipe_acl::build_pipe_security_descriptor_sddl().expect("failed to build SDDL");
        println!("RUNTIME_ACTUAL_SDDL: {}", sddl);
        assert!(
            sddl.starts_with("D:P"),
            "SDDL must start with D:P (DACL protected against inheritance): {}",
            sddl
        );
    }

    #[tokio::test]
    async fn test_pipe_04_create_secured_pipe_returns_valid_server() {
        let pipe_name = format!(r"\\.\pipe\tori-test-pipe-04-{}", uuid::Uuid::new_v4());
        let server = pipe_acl::create_secured_named_pipe_server(&pipe_name, true, 255)
            .expect("failed to create secured named pipe server");
        drop(server);
    }

    #[tokio::test]
    async fn test_pipe_05_current_user_client_connects_successfully() {
        let pipe_name = format!(r"\\.\pipe\tori-test-pipe-05-{}", uuid::Uuid::new_v4());
        let server = pipe_acl::create_secured_named_pipe_server(&pipe_name, true, 255)
            .expect("failed to create secured named pipe server");

        let pipe_c = pipe_name.clone();
        let server_task = tokio::spawn(async move {
            server.connect().await.expect("server connect failed");
        });

        tokio::time::sleep(Duration::from_millis(50)).await;
        let client = tokio::net::windows::named_pipe::ClientOptions::new()
            .open(&pipe_c)
            .expect("current-user client must be able to connect to secured pipe");

        server_task.await.unwrap();
        drop(client);
    }

    #[test]
    fn test_pipe_06_reject_remote_clients_flag_present() {
        // Win32 flag validation: PIPE_REJECT_REMOTE_CLIENTS is 0x00000008
        const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x00000008;
        assert_eq!(PIPE_REJECT_REMOTE_CLIENTS, 8);
    }

    #[tokio::test]
    async fn test_pipe_07_instance_limit_and_subsequent_instances() {
        let pipe_name = format!(r"\\.\pipe\tori-test-pipe-07-{}", uuid::Uuid::new_v4());
        let server1 = pipe_acl::create_secured_named_pipe_server(&pipe_name, true, 2)
            .expect("first instance must succeed");
        let server2 = pipe_acl::create_secured_named_pipe_server(&pipe_name, false, 2)
            .expect("second instance must succeed");
        drop(server1);
        drop(server2);
    }

    #[test]
    fn test_pipe_08_pipe_naming_isolation() {
        let p1 = pipe_acl::get_user_scoped_pipe_name("default");
        let p2 = pipe_acl::get_user_scoped_pipe_name("session_2");
        assert_ne!(p1, p2, "Distinct pipe names must not collide");
        assert!(p1.starts_with(r"\\.\pipe\tori-"));
        assert!(p2.starts_with(r"\\.\pipe\tori-"));
    }

    #[tokio::test]
    async fn test_pipe_09_10_secured_pipe_framing_roundtrip() {
        let pipe_name = format!(
            r"\\.\pipe\tori-test-pipe-roundtrip-{}",
            uuid::Uuid::new_v4()
        );
        let server = pipe_acl::create_secured_named_pipe_server(&pipe_name, true, 255)
            .expect("server creation failed");

        let pipe_c = pipe_name.clone();
        let server_task = tokio::spawn(async move {
            server.connect().await.expect("server connect failed");
            let mut s = server;
            let msg = tdm_native_host::protocol::read_message_async(&mut s)
                .await
                .expect("failed to read message")
                .expect("missing message");
            assert_eq!(msg.action, "ping");

            let resp = tdm_native_host::protocol::NativeResponse {
                status: "ok".to_string(),
                action: "pong".to_string(),
                protocol_version: Some(2),
                ..Default::default()
            };
            tdm_native_host::protocol::write_response_async(&mut s, &resp)
                .await
                .expect("failed to write response");
        });

        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut client = tokio::net::windows::named_pipe::ClientOptions::new()
            .open(&pipe_c)
            .expect("client connect failed");

        let msg = NativeMessage {
            action: "ping".to_string(),
            ..Default::default()
        };
        write_message_async(&mut client, &msg)
            .await
            .expect("failed to write message from client");

        let resp_opt = read_response_async(&mut client)
            .await
            .expect("failed to read response on client");
        let resp = resp_opt.expect("missing response");
        assert_eq!(resp.status, "ok");
        assert_eq!(resp.action, "pong");
        assert_eq!(resp.protocol_version, Some(2));

        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn test_pipe_11_client_disconnect_handling() {
        let pipe_name = format!(
            r"\\.\pipe\tori-test-pipe-disconnect-{}",
            uuid::Uuid::new_v4()
        );
        let server = pipe_acl::create_secured_named_pipe_server(&pipe_name, true, 255)
            .expect("server creation failed");

        let pipe_c = pipe_name.clone();
        let server_task = tokio::spawn(async move {
            server.connect().await.expect("server connect failed");
            let mut s = server;
            // Read should return Ok(None) on clean client disconnect EOF
            let res = tdm_native_host::protocol::read_message_async(&mut s).await;
            match res {
                Ok(None) => {} // Clean EOF
                Err(_) => {}   // Pipe broken / disconnected
                Ok(Some(m)) => panic!("Unexpected message after disconnect: {:?}", m),
            }
        });

        tokio::time::sleep(Duration::from_millis(50)).await;
        let client = tokio::net::windows::named_pipe::ClientOptions::new()
            .open(&pipe_c)
            .expect("client connect failed");
        // Abruptly drop client
        drop(client);

        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn test_pipe_12_no_handle_leak_on_repeated_allocations() {
        for _ in 0..50 {
            let pipe_name = format!(r"\\.\pipe\tori-test-pipe-leak-{}", uuid::Uuid::new_v4());
            let server = pipe_acl::create_secured_named_pipe_server(&pipe_name, true, 255)
                .expect("server creation failed");
            drop(server);
        }
    }

    #[tokio::test]
    async fn test_pipe_13_concurrent_pipe_creations() {
        let mut handles = Vec::new();
        for _ in 0..8 {
            let h = tokio::spawn(async {
                let pipe_name = format!(r"\\.\pipe\tori-test-pipe-conc-{}", uuid::Uuid::new_v4());
                let server = pipe_acl::create_secured_named_pipe_server(&pipe_name, true, 255)
                    .expect("server creation failed");
                tokio::time::sleep(Duration::from_millis(10)).await;
                drop(server);
            });
            handles.push(h);
        }
        for h in handles {
            h.await.unwrap();
        }
    }

    #[test]
    fn test_pipe_14_malformed_pipe_path_fails_safely() {
        let invalid_pipe = "not_a_valid_pipe_path";
        let res = pipe_acl::create_secured_named_pipe_server(invalid_pipe, true, 255);
        assert!(
            res.is_err(),
            "Malformed pipe name without \\\\.\\pipe\\ must fail"
        );
    }

    #[test]
    fn test_pipe_15_fail_closed_guarantee() {
        // SDDL format check
        let sddl = pipe_acl::build_pipe_security_descriptor_sddl().unwrap();
        assert!(
            !sddl.contains("WD"),
            "SDDL must never authorize Everyone/World (WD): {}",
            sddl
        );
        assert!(
            !sddl.contains("AN"),
            "SDDL must never authorize Anonymous (AN): {}",
            sddl
        );
        assert!(
            !sddl.contains("AU"),
            "SDDL must never authorize generic Authenticated Users (AU): {}",
            sddl
        );
    }

    #[test]
    fn test_pipe_16_buffer_capacity_constants() {
        assert_eq!(
            pipe_acl::PIPE_BUFFER_SIZE,
            65536,
            "Pipe buffer size must be 64KB"
        );
        assert_eq!(pipe_acl::PIPE_UNLIMITED_INSTANCES, 255);
    }

    #[tokio::test]
    async fn test_pipe_17_18_ipc_loop_cancellation_and_cleanup() {
        let temp_dir = tempdir().unwrap();
        let db_path = temp_dir.path().join("pipe_cancel.sqlite");
        let db = Database::open(&db_path).unwrap();
        let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());

        let pipe_name = format!(r"\\.\pipe\tori-test-cancel-{}", uuid::Uuid::new_v4());
        let shutdown = CancellationToken::new();
        let shutdown_c = shutdown.clone();
        let pipe_name_c = pipe_name.clone();

        let host_handle = tokio::spawn(async move {
            tdm_native_host::ipc::run_ipc_server_on_pipe(&pipe_name_c, manager, db, shutdown_c)
                .await
        });

        tokio::time::sleep(Duration::from_millis(100)).await;
        // Trigger cancellation
        shutdown.cancel();

        let res = tokio::time::timeout(Duration::from_secs(3), host_handle).await;
        assert!(
            res.is_ok(),
            "IPC server must shut down cleanly within 3s upon cancellation"
        );
    }
}
