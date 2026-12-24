//! Sortwyn index service. Runs as LocalSystem, reads the drives, answers searches over a pipe.
//! It never writes, moves or deletes user files — moving files is done by the app, as the user.
//!   sortwyn-service.exe              (started by the Service Control Manager)
//!   sortwyn-service.exe --console    (development: same thing in a console, elevated)
mod core;
mod pipe;

use std::ffi::OsString;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use windows_service::service::{ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

pub const SERVICE_NAME: &str = "SortwynIndex";

fn start(state: Arc<State>) -> (std::thread::JoinHandle<()>, std::thread::JoinHandle<()>) {
    let s1 = state.clone();
    let worker = std::thread::spawn(move || core::run(&s1));
    let s2 = state.clone();
    let server = std::thread::spawn(move || pipe::serve(s2));
    (worker, server)
}

use core::State;

fn stop(state: &State, worker: std::thread::JoinHandle<()>, server: std::thread::JoinHandle<()>) {
    state.stop.store(true, Ordering::SeqCst);
    pipe::poke();
    let _ = server.join();
    let _ = worker.join(); // saves the snapshot on the way out
}

define_windows_service!(ffi_service_main, service_main);

fn service_main(_args: Vec<OsString>) {
    let state = Arc::new(State::new());
    let (tx, rx) = std::sync::mpsc::channel();
    let handler = move |ev| match ev {
        ServiceControl::Stop | ServiceControl::Shutdown => { let _ = tx.send(()); ServiceControlHandlerResult::NoError }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let Ok(status) = service_control_handler::register(SERVICE_NAME, handler) else { return };
    let set = |s: ServiceState, wait: u64| {
        let _ = status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: s,
            controls_accepted: if s == ServiceState::Running { ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN } else { ServiceControlAccept::empty() },
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::from_secs(wait),
            process_id: None,
        });
    };
    set(ServiceState::Running, 0);
    let (worker, server) = start(state.clone());
    let _ = rx.recv();
    set(ServiceState::StopPending, 30);
    stop(&state, worker, server);
    set(ServiceState::Stopped, 0);
}

/// `--install`: registers this exe as the auto-start "Sortwyn Index" service (LocalSystem,
/// restarts by itself if it ever crashes) and starts it. Run elevated (the installer does).
fn install() -> windows_service::Result<()> {
    use windows_service::service::{ServiceAccess, ServiceAction, ServiceActionType, ServiceErrorControl, ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceStartType};
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    let mgr = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)?;
    // an older install: replace it so the path and settings are current
    let _ = uninstall();
    let info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from("Sortwyn Index"),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: std::env::current_exe().map_err(windows_service::Error::Winapi)?,
        launch_arguments: vec![],
        dependencies: vec![],
        account_name: None, // LocalSystem: needed to read the drives' file tables
        account_password: None,
    };
    let svc = mgr.create_service(&info, ServiceAccess::CHANGE_CONFIG | ServiceAccess::START)?;
    svc.set_description("Keeps Sortwyn's file index up to date so searches are instant. Read-only: it never changes your files.")?;
    svc.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 3600)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![
            ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(10) },
            ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(60) },
            ServiceAction { action_type: ServiceActionType::None, delay: Duration::default() },
        ]),
    })?;
    svc.start::<&str>(&[])?;
    Ok(())
}

/// `--uninstall`: stops and removes the service (its index files in ProgramData stay until the
/// uninstaller removes the folder).
fn uninstall() -> windows_service::Result<()> {
    use windows_service::service::ServiceAccess;
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    let mgr = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let svc = mgr.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE)?;
    if svc.query_status()?.current_state != ServiceState::Stopped {
        let _ = svc.stop();
        for _ in 0..60 {
            if svc.query_status().map(|s| s.current_state == ServiceState::Stopped).unwrap_or(true) { break; }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    svc.delete()?;
    drop(svc);
    // deletion completes once every handle is closed
    for _ in 0..20 {
        if mgr.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS).is_err() { break; }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--install") {
        match install() { Ok(()) => println!("Sortwyn Index service installed and started."), Err(e) => { eprintln!("install failed: {e}"); std::process::exit(1); } }
        return;
    }
    if args.iter().any(|a| a == "--uninstall") {
        match uninstall() { Ok(()) => println!("Sortwyn Index service removed."), Err(e) => { eprintln!("uninstall: {e}"); std::process::exit(1); } }
        return;
    }
    if args.iter().any(|a| a == "--console") {
        let state = Arc::new(State::new());
        let (worker, server) = start(state.clone());
        // --for-secs N: stop by itself (tests start it elevated and hidden, with no console to type in)
        if let Some(n) = args.iter().position(|a| a == "--for-secs").and_then(|i| args.get(i + 1)).and_then(|s| s.parse::<u64>().ok()) {
            std::thread::sleep(Duration::from_secs(n));
            stop(&state, worker, server);
            let log = state.log.lock().unwrap().join("\n");
            let _ = std::fs::write(core::data_dir().join("console_log.txt"), log);
            return;
        }
        // run until stdin closes or "q" is typed
        let mut line = String::new();
        loop {
            line.clear();
            if std::io::stdin().read_line(&mut line).map(|n| n == 0).unwrap_or(true) || line.trim() == "q" { break; }
        }
        stop(&state, worker, server);
        return;
    }
    if let Err(e) = service_dispatcher::start(SERVICE_NAME, ffi_service_main) {
        eprintln!("not started by the service manager ({e}). For development run: sortwyn-service.exe --console");
    }
}
