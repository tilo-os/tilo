//! The walk host: a person's server and a laptop of theirs, for a phone in an Android emulator to
//! sign in to. It starts the server on this computer and writes the phone a ticket (the emulator
//! reaches this computer's loopback as `10.0.2.2`), then answers files in `$WALK_DIR`:
//!
//! - `stop` ends the host;
//! - `tell` has the person told a question with an Approve button, about `tell-in`'s workspace
//!   (else the one the phone joins);
//! - `toldlog` prints what the person was told;
//! - `workspaces` founds the number of further workspaces it says, so a list has more than a
//!   screen to scroll;
//! - `ticket`, `workspace` and `host-files.txt` are written for the walk's driver to read.
//!
//! It runs by hand through `crates/desktop/phone/tests/walk_host.rs`, with `WALK_DIR` naming its
//! control directory and `WALK_TL_APPS` the `apps/tl` tree; `tools/android-walk/README.md` has the
//! steps.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::format_push_string,
    clippy::default_trait_access,
    reason = "the walk host is a script a person runs by hand"
)]

tilo_automerge_isolate::test_worker!();

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tilo_device_identity::login::Reached;

/// This computer's loopback as an emulator reaches it.
const EMULATOR_HOST: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);

fn emulator_url(url: &str) -> String {
    url.replace("127.0.0.1", &EMULATOR_HOST.to_string())
        .replace("localhost", &EMULATOR_HOST.to_string())
}

fn to_emulator(reached: &mut Reached) {
    let host = IpAddr::V4(EMULATOR_HOST);
    let mut direct: Vec<SocketAddr> = reached
        .direct
        .iter()
        .filter(|a| a.ip().is_loopback())
        .map(|a| SocketAddr::new(host, a.port()))
        .collect();
    direct.dedup();
    reached.direct = direct;
    reached.relay = reached.relay.as_deref().map(emulator_url);
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn tapp_of(app: &str, scratch: &Path, tl_apps: &Path) -> PathBuf {
    use tilolang_cli::package::{self, BuildOptions};
    let source = scratch.join("tl");
    let dirs = tilolang_cli::package_dirs(&tl_apps.join(app), &[tl_apps.to_path_buf()]).unwrap();
    for dir in &dirs {
        copy_tree(dir, &source.join(dir.file_name().unwrap()));
    }
    let publisher = tilolang_cli::identity_at(&scratch.join("publisher.json")).unwrap();
    let built = package::build(
        &BuildOptions {
            dir: source.join(app),
            search: vec![source.clone(), tl_apps.to_path_buf()],
            out: scratch.join("tapps"),
            tilo_runtime: package::DEFAULT_TILO_RUNTIME.to_owned(),
            tilolang_runtime: package::default_tilolang_runtime(),
            version: "0.1.0".to_owned(),
            locked: false,
        },
        &publisher,
    )
    .unwrap_or_else(|error| panic!("{app} builds: {error}"));
    built.last().expect("built").tapp.clone()
}

#[test]
#[ignore = "walk host, run by hand"]
fn walk_host() {
    let _ = tracing_subscriber::fmt().try_init();
    let dir = PathBuf::from(std::env::var("WALK_DIR").expect("WALK_DIR"));
    let tl_apps = PathBuf::from(std::env::var("WALK_TL_APPS").expect("WALK_TL_APPS"));
    let scratch = dir.join("tapps");
    std::fs::create_dir_all(&scratch).unwrap();
    let tapps: Vec<PathBuf> = ["notes", "files"]
        .iter()
        .map(|app| tapp_of(app, &scratch.join(app), &tl_apps))
        .collect();
    for tapp in &tapps {
        crate::server::install_on_device(tapp);
    }
    let server = crate::server::Server::start();
    crate::server::serving_tilolang(&server);
    for tapp in &tapps {
        server.install(tapp);
    }
    eprintln!("installed notes and files");
    let mut entry = server.entry();
    to_emulator(&mut entry.server);
    let laptop = crate::support::Issuing::start(
        server.runtime.handle(),
        &server.person,
        entry.clone(),
        server.workspaces(),
    )
    .unwrap();
    let mut ticket = tilo_device_identity::login::Ticket::parse(&laptop.ticket()).unwrap();
    to_emulator(&mut ticket.issuer);
    std::fs::write(dir.join("ticket"), ticket.encode()).unwrap();
    std::fs::write(dir.join("workspace"), &server.workspace).unwrap();
    eprintln!(
        "entry: {entry:?}\nissuer: {:?}\nrelay: {}\nREADY",
        ticket.issuer,
        server.relay_url()
    );

    let push_state = dir.join("push-state");
    std::fs::create_dir_all(&push_state).unwrap();
    let sender = server
        .runtime
        .block_on(async {
            tilo_runtime::device::keep::web_push::WebPush::open(
                &push_state,
                "mailto:walk@example.com",
            )
        })
        .unwrap()
        .telling(server.workspaces());
    server.runtime.spawn(
        tilo_app_host::agents::telling::Teller::new(server.workspaces(), Arc::new(sender)).run(),
    );
    let person = server.person.verifying_key().to_bytes();

    let workspaces = server.workspaces();
    let content = tilo_workspace_service::content::routes_content(
        &workspaces,
        Arc::new(MemoryShelf::default()),
    );
    let files = tilo_workspace_service::files::Paths::new(
        workspaces.clone(),
        Some(Arc::clone(&content.content)),
        server.runtime.handle().clone(),
    );
    loop {
        if dir.join("stop").exists() {
            break;
        }
        if let Ok(words) = std::fs::read_to_string(dir.join("tell")) {
            let _ = std::fs::remove_file(dir.join("tell"));
            let told = tilo_person_services::PersonServices::of(&workspaces).tell(
                &person,
                tilo_person_services::ToTell {
                    kind: tilo_person_services::person_telling::Kind::Question,
                    words: words.trim().to_owned(),
                    title: "Deploy".to_owned(),
                    actions: vec![tilo_person_services::person_telling::Offered {
                        id: "approve".to_owned(),
                        label: "Approve".to_owned(),
                        main: true,
                        target: tilo_person_services::person_telling::OfferedTarget {
                            app: "so.tilo.notes".to_owned(),
                            record: String::new(),
                            resource: "notes".to_owned(),
                            action: "approve".to_owned(),
                        },
                        arguments: Default::default(),
                    }],
                    about: Some(tilo_person_services::person_telling::About {
                        workspace: std::fs::read_to_string(dir.join("tell-in"))
                            .map_or_else(|_| server.workspace.clone(), |w| w.trim().to_owned()),
                        app: "so.tilo.notes".to_owned(),
                        record: String::new(),
                        resource: String::new(),
                    }),
                    ..tilo_person_services::ToTell::default()
                },
            );
            eprintln!("TOLD {told:?}");
        }
        if let Ok(count) = std::fs::read_to_string(dir.join("workspaces")) {
            let _ = std::fs::remove_file(dir.join("workspaces"));
            let count: usize = count.trim().parse().unwrap_or(0);
            for index in 0..count {
                let id = server.host.create(&format!("Walk {index:02}"));
                eprintln!("WORKSPACE {index} {id}");
            }
        }
        if dir.join("toldlog").exists() {
            let _ = std::fs::remove_file(dir.join("toldlog"));
            let list = tilo_person_services::PersonServices::of(&workspaces).told_after(&person, 0);
            eprintln!("TOLDLOG {list:?}");
        }
        let mut out = String::new();
        let mut folders = vec![String::new()];
        while let Some(folder) = folders.pop() {
            match files.list(&server.workspace, &folder) {
                Ok(entries) => {
                    for e in entries {
                        let path = if folder.is_empty() {
                            e.name.clone()
                        } else {
                            format!("{folder}/{}", e.name)
                        };
                        out.push_str(&format!("{path}\t{e:?}\n"));
                        if format!("{:?}", e.kind).to_lowercase().contains("dir") {
                            folders.push(path);
                        }
                    }
                }
                Err(error) => out.push_str(&format!("list {folder:?}: {error}\n")),
            }
        }
        std::fs::write(dir.join("host-files.txt"), out).unwrap();
        std::thread::park_timeout(Duration::from_secs(2));
    }
    drop(laptop);
}

#[derive(Default)]
struct MemoryShelf(std::sync::Mutex<std::collections::HashMap<(String, String, String), Vec<u8>>>);

impl tilo_workspace_service::content::ContentShelf for MemoryShelf {
    fn read(
        &self,
        scope: &tilo_workspace_service::content::ContentScope,
        hash: &str,
    ) -> Option<Vec<u8>> {
        self.0
            .lock()
            .unwrap()
            .get(&(scope.workspace.clone(), scope.app.clone(), hash.to_owned()))
            .cloned()
    }

    fn keep(
        &self,
        scope: &tilo_workspace_service::content::ContentScope,
        hash: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        self.0.lock().unwrap().insert(
            (scope.workspace.clone(), scope.app.clone(), hash.to_owned()),
            bytes.to_vec(),
        );
        Ok(())
    }
}
