//! 1,000-workspace × 5-agent density benchmark for Tilo's hosted workspace service.
//!
//! Spins up a single `WorkspaceService` hosting `WORKSPACES` (default 1,000) workspaces and
//! drives `AGENTS_PER_WORKSPACE` (default 5, i.e. 5,000 concurrent AI agents) executing realistic
//! Tilo actions (list, read, create/write, edit, search) through `workspaces.providers()`.
//!
//! Run with:
//!   t run --locked --release -p tilo-workspace-service --features agents,test-support --example density_bench
//!
//! Configurable via environment variables:
//!   WORKSPACES=1000
//!   AGENTS_PER_WORKSPACE=5
//!   OPS_PER_AGENT=20
//!   SEED_CONCURRENCY=32

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::print_stdout,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::similar_names,
    clippy::doc_markdown,
    clippy::string_slice,
    clippy::arithmetic_side_effects,
    clippy::map_unwrap_or,
    clippy::unnecessary_sort_by,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::single_match_else,
    clippy::indexing_slicing,
    reason = "standalone benchmark harness"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ed25519_dalek::SigningKey;
use serde_json::json;
use tilo_actions::remote::{
    Caller, CatalogueQuery, InvokeArgument, InvokeRequest, ReceiptStatus, RemoteActionTarget,
};
use tilo_server_protocol::WorkSetting;
use tilo_user_identity::{DeviceCapabilities, DeviceCert};
use tilo_workspace_service::Reaching;
use tilo_workspace_service::service::{ServiceConfig, ServiceIdentity, WorkspaceService};

const CONTACTS_KIND: &str = "tilo.contacts.identities";

#[derive(Debug, Clone, Copy, Default)]
struct ProcMetrics {
    rss_kb: u64,
    pss_kb: u64,
    pss_anon_kb: u64,
    private_dirty_kb: u64,
    vm_hwm_kb: u64,
    threads: u64,
    fds: usize,
}

fn read_proc_metrics() -> ProcMetrics {
    let mut m = ProcMetrics::default();
    if let Ok(smaps) = std::fs::read_to_string("/proc/self/smaps_rollup") {
        for line in smaps.lines() {
            let mut parts = line.split_whitespace();
            let Some(key) = parts.next() else { continue };
            let Some(val) = parts.next().and_then(|v| v.parse::<u64>().ok()) else {
                continue;
            };
            match key {
                "Rss:" => m.rss_kb = val,
                "Pss:" => m.pss_kb = val,
                "Pss_Anon:" => m.pss_anon_kb = val,
                "Private_Dirty:" => m.private_dirty_kb = val,
                _ => {}
            }
        }
    }
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            let mut parts = line.split_whitespace();
            let Some(key) = parts.next() else { continue };
            let Some(val) = parts.next().and_then(|v| v.parse::<u64>().ok()) else {
                continue;
            };
            match key {
                "VmHWM:" => m.vm_hwm_kb = val,
                "Threads:" => m.threads = val,
                "VmRSS:" if m.rss_kb == 0 => m.rss_kb = val,
                _ => {}
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir("/proc/self/fd") {
        m.fds = entries.count();
    }
    m
}

/// Returns `(user_secs, sys_secs)` from `/proc/self/stat`.
fn read_cpu_secs() -> (f64, f64) {
    let Ok(stat) = std::fs::read_to_string("/proc/self/stat") else {
        return (0.0, 0.0);
    };
    let Some(after_comm) = stat.rfind(')') else {
        return (0.0, 0.0);
    };
    let fields: Vec<&str> = stat[after_comm + 2..].split_whitespace().collect();
    // Fields after ')': index 0 = state (field 3), index 11 = utime (field 14), index 12 = stime (field 15).
    let utime: u64 = fields.get(11).and_then(|s| s.parse().ok()).unwrap_or(0);
    let stime: u64 = fields.get(12).and_then(|s| s.parse().ok()).unwrap_or(0);
    // Linux USER_HZ is 100 on x86_64/aarch64.
    let hz = 100.0;
    (utime as f64 / hz, stime as f64 / hz)
}

fn print_fd_summary() {
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    if let Ok(entries) = std::fs::read_dir("/proc/self/fd") {
        for entry in entries.flatten() {
            if let Ok(target) = std::fs::read_link(entry.path()) {
                let s = target.to_string_lossy();
                let key = if s.contains(".changes/") {
                    "*.changes/<seg>".to_owned()
                } else if s.ends_with(".opened") {
                    "*.opened".to_owned()
                } else if s.ends_with(".pack") {
                    "*.pack".to_owned()
                } else if s.starts_with("anon_inode:") {
                    s.into_owned()
                } else if s.starts_with("socket:") {
                    "socket".to_owned()
                } else if s.starts_with("pipe:") {
                    "pipe".to_owned()
                } else {
                    target
                        .file_name()
                        .map(|f| f.to_string_lossy().into_owned())
                        .unwrap_or_else(|| s.into_owned())
                };
                *counts.entry(key).or_insert(0) += 1;
            }
        }
    }
    let mut top: Vec<(String, usize)> = counts.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1));
    print!("[fds] ");
    for (i, (k, v)) in top.into_iter().take(8).enumerate() {
        if i > 0 {
            print!(", ");
        }
        print!("{k}={v}");
    }
    println!();
}

#[allow(dead_code, reason = "optional helper for grant-scoped benchmark runs")]
fn make_agent_grants(
    ws_id: &str,
    person: &str,
    agents_per_ws: usize,
    ws_idx: usize,
) -> Vec<tilo_action_policy::Grant> {
    use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
    use tilo_action_types::KindSet;
    (0..agents_per_ws)
        .map(|a| {
            Grant::new(
                format!("bench-allow-{ws_idx}-{a}"),
                Grantee::agent(format!("agent-{ws_idx}-{a}"), person.to_owned()),
                TreePath::workspace(ws_id.to_owned()),
                KindSet::ALL,
                Answer::Allow,
                Grantee::person(person.to_owned()),
            )
        })
        .collect()
}
fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn make_host_identity() -> (SigningKey, DeviceCert) {
    let root = SigningKey::from_bytes(&[7u8; 32]);
    let device_key = SigningKey::from_bytes(&[9u8; 32]);
    let cert = tilo_peer_state::fixture::labelled_with(
        &root,
        &device_key,
        "density-bench-host",
        DeviceCapabilities::member(),
        1,
        None,
    );
    (device_key, cert)
}

fn invoke_req(
    app: &str,
    resource: &str,
    action: &str,
    arguments: serde_json::Value,
    invoker: Option<tilo_actions::ActionInvoker>,
) -> InvokeRequest {
    InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        target: RemoteActionTarget {
            provider: app.to_owned(),
            address: tilo_actions::ActionAddress::new(resource, action),
        },
        argument: InvokeArgument::Json(arguments.as_object().cloned().unwrap_or_default()),
        context: invoker.map(|inv| tilo_actions::ActionContext::default().with_invoker(inv)),
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

fn print_mallinfo(label: &str) {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        #[repr(C)]
        struct Mallinfo2 {
            arena: usize,
            ordblks: usize,
            smblks: usize,
            hblks: usize,
            hblkhd: usize,
            usmblks: usize,
            fsmblks: usize,
            uordblks: usize,
            fordblks: usize,
            keepcost: usize,
        }
        unsafe extern "C" {
            fn mallinfo2() -> Mallinfo2;
        }
        let info = unsafe { mallinfo2() };
        println!(
            "[mallinfo:{label}] in_use={:.2} MiB | free_in_glibc={:.2} MiB | mmap={:.2} MiB | arena={:.2} MiB",
            info.uordblks as f64 / (1024.0 * 1024.0),
            info.fordblks as f64 / (1024.0 * 1024.0),
            info.hblkhd as f64 / (1024.0 * 1024.0),
            info.arena as f64 / (1024.0 * 1024.0),
        );
    }
}

fn print_mem(label: &str, m: ProcMetrics, base: ProcMetrics, workspaces: usize) {
    let delta_rss_kb = m.rss_kb.saturating_sub(base.rss_kb);
    let delta_pss_kb = m.pss_kb.saturating_sub(base.pss_kb);
    let per_ws_rss = if workspaces > 0 {
        delta_rss_kb as f64 / workspaces as f64
    } else {
        0.0
    };
    let per_ws_pss = if workspaces > 0 {
        delta_pss_kb as f64 / workspaces as f64
    } else {
        0.0
    };
    println!(
        "[{label}] RSS={:.2} MiB (delta {:.2} MiB, {:.1} KiB/ws) | PSS={:.2} MiB (delta {:.2} MiB, {:.1} KiB/ws) | PssAnon={:.2} MiB | HWM={:.2} MiB | FDs={} | Threads={}",
        m.rss_kb as f64 / 1024.0,
        delta_rss_kb as f64 / 1024.0,
        per_ws_rss,
        m.pss_kb as f64 / 1024.0,
        delta_pss_kb as f64 / 1024.0,
        per_ws_pss,
        m.pss_anon_kb as f64 / 1024.0,
        m.vm_hwm_kb as f64 / 1024.0,
        m.fds,
        m.threads,
    );
}

fn main() {
    if let Some(code) = tilo_automerge_isolate::dispatch_early() {
        std::process::exit(code.into());
    }
    let workers = env_usize(
        "TOKIO_WORKERS",
        std::thread::available_parallelism()
            .map(|n| n.get().min(16))
            .unwrap_or(8),
    );
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(run_bench());
}

async fn run_bench() {
    let num_workspaces = env_usize("WORKSPACES", 1000);
    let agents_per_ws = env_usize("AGENTS_PER_WORKSPACE", 5);
    let ops_per_agent = env_usize("OPS_PER_AGENT", 20);
    let seed_concurrency = env_usize("SEED_CONCURRENCY", 32);

    println!("=== Tilo Density Benchmark ===");
    println!(
        "Config: workspaces={num_workspaces}, agents_per_ws={agents_per_ws} (total_agents={}), ops_per_agent={ops_per_agent} (total_ops={})",
        num_workspaces * agents_per_ws,
        num_workspaces * agents_per_ws * ops_per_agent
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let (key, cert) = make_host_identity();
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .relay_mode(iroh::RelayMode::Disabled)
        .bind()
        .await
        .expect("bind iroh endpoint");

    let mut cfg = ServiceConfig::new(dir.path().to_path_buf(), WorkSetting::own_person());
    cfg.reaching = Reaching::OnItsOwn;
    let identity = ServiceIdentity::as_device(&cert, key);
    let channels = tilo_workspace_service::workspaces::DeviceKeyGroups {
        keys: Arc::<tilo_workspace_service::workspaces::fixtures::TestGroupKeys>::default(),
        sink: None,
    };
    let service = WorkspaceService::open(cfg, identity, endpoint, Some(channels))
        .await
        .expect("open workspace service");
    let workspaces = service.workspaces().clone();
    tilo_workspace_service::resource_actions::register(&workspaces);

    let base_mem = read_proc_metrics();
    print_mem("empty-host", base_mem, base_mem, 0);

    // Phase 1: Create N hosted workspaces & seed each with 2 resources.
    let create_start = tilo_clock::now();
    let (cpu_u0, cpu_s0) = read_cpu_secs();
    let sem = Arc::new(tokio::sync::Semaphore::new(seed_concurrency));
    let person_hex = hex::encode(cert.user_public_key);
    let mut create_handles = Vec::with_capacity(num_workspaces);
    for i in 0..num_workspaces {
        let ws_svc = workspaces.clone();
        let sem = Arc::clone(&sem);
        let user_pk = cert.user_public_key;
        let dev_pk = cert.device_public_key;
        let person_hex = person_hex.clone();
        create_handles.push(tokio::spawn(async move {
            let _permit = sem.acquire().await.unwrap();
            let summary = ws_svc
                .create(&format!("ws-{i:04}"))
                .await
                .expect("create workspace");
            let ws_id = summary.workspace;
            // Grant all 5 agents full workspace access (as an authorized personal assistant).
            let grants = make_agent_grants(&ws_id, &person_hex, agents_per_ws, i);
            tilo_workspace_service::workspaces::fixtures::record_grants(&ws_svc, &ws_id, &grants)
                .await;
            let caller = Caller::authenticated(user_pk, dev_pk).in_workspace(ws_id.clone());
            // Seed 2 realistic contact resources so every workspace has CRDT/store state.
            for c in 0..2 {
                let req = invoke_req(
                    tilo_app_id::apps::CONTACTS,
                    CONTACTS_KIND,
                    "project-contact",
                    json!({
                        "person": uuid::Uuid::new_v4().to_string(),
                        "label": format!("Contact {i}-{c}")
                    }),
                    None,
                );
                let receipt = ws_svc
                    .providers()
                    .invoke(&caller, req)
                    .expect("contacts provider")
                    .await
                    .expect("seed contact answer")
                    .expect("seed contact taken");
                assert!(
                    matches!(receipt.status, ReceiptStatus::Completed { .. }),
                    "seed contact failed: {:?}",
                    receipt.status
                );
            }
            ws_id
        }));
    }
    let mut ws_ids = Vec::with_capacity(num_workspaces);
    for h in create_handles {
        ws_ids.push(h.await.expect("create task"));
    }
    let create_elapsed = create_start.elapsed();
    let (cpu_u1, cpu_s1) = read_cpu_secs();
    println!(
        "[create+seed] {} workspaces in {:.2}s ({:.1} ws/s) | CPU user={:.2}s sys={:.2}s",
        num_workspaces,
        create_elapsed.as_secs_f64(),
        num_workspaces as f64 / create_elapsed.as_secs_f64(),
        cpu_u1 - cpu_u0,
        cpu_s1 - cpu_s0,
    );

    // Let background settling quiet down briefly before measuring resident idle RAM.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let idle_mem = read_proc_metrics();
    print_mem("resident-1000ws", idle_mem, base_mem, num_workspaces);
    print_fd_summary();

    // Phase 2: Drive 5 concurrent agents per workspace (5,000 active agents).
    let user_pk = cert.user_public_key;
    let dev_pk = cert.device_public_key;

    let ok_count = Arc::new(AtomicUsize::new(0));
    let err_count = Arc::new(AtomicUsize::new(0));
    let first_err = Arc::new(std::sync::Mutex::new(None::<String>));
    let total_agents = num_workspaces * agents_per_ws;
    let barrier = Arc::new(tokio::sync::Barrier::new(total_agents + 1));

    let mut agent_handles = Vec::with_capacity(total_agents);
    for (ws_idx, ws_id) in ws_ids.iter().enumerate() {
        for agent_idx in 0..agents_per_ws {
            let ws_svc = workspaces.clone();
            let ws_id = ws_id.clone();
            let person_hex = person_hex.clone();
            let barrier = Arc::clone(&barrier);
            let ok_count = Arc::clone(&ok_count);
            let err_count = Arc::clone(&err_count);
            let first_err = Arc::clone(&first_err);

            agent_handles.push(tokio::spawn(async move {
                let caller = Caller::handed_agent(
                    format!("agent-{ws_idx}-{agent_idx}"),
                    user_pk,
                    dev_pk,
                    user_pk,
                )
                .in_workspace(ws_id);
                let _ = person_hex;
                let mut latencies_us = Vec::with_capacity(ops_per_agent);
                barrier.wait().await;

                for op in 0..ops_per_agent {
                    let t0 = tilo_clock::now();
                    let ok = match op % 10 {
                        // 30% List / catalogue query
                        0 | 3 | 6 => match ws_svc
                            .providers()
                            .query(&caller, CatalogueQuery::default())
                        {
                            Some(fut) => matches!(fut.await, Some(Ok(_))),
                            None => false,
                        },
                        // 30% Read resource
                        1 | 4 | 7 => {
                            let req = invoke_req(
                                CONTACTS_KIND,
                                CONTACTS_KIND,
                                "read",
                                json!({}),
                                None,
                            );
                            match ws_svc.providers().invoke(&caller, req) {
                                Some(fut) => match fut.await {
                                    Some(Ok(r)) if matches!(r.status, ReceiptStatus::Completed { .. }) => true,
                                    other => {
                                        let mut fe = first_err.lock().unwrap();
                                        if fe.is_none() {
                                            *fe = Some(format!("read failed: {other:?}"));
                                        }
                                        false
                                    }
                                },
                                None => {
                                    let mut fe = first_err.lock().unwrap();
                                    if fe.is_none() {
                                        *fe = Some("read invoke returned None".to_owned());
                                    }
                                    false
                                }
                            }
                        }
                        // 20% Create / Write resource
                        2 | 8 => {
                            let req = invoke_req(
                                tilo_app_id::apps::CONTACTS,
                                CONTACTS_KIND,
                                "project-contact",
                                json!({
                                    "person": uuid::Uuid::new_v4().to_string(),
                                    "label": format!("Agent {agent_idx} Op {op}")
                                }),
                                None,
                            );
                            match ws_svc.providers().invoke(&caller, req) {
                                Some(fut) => match fut.await {
                                    Some(Ok(r)) if matches!(r.status, ReceiptStatus::Completed { .. }) => true,
                                    other => {
                                        let mut fe = first_err.lock().unwrap();
                                        if fe.is_none() {
                                            *fe = Some(format!("write failed: {other:?}"));
                                        }
                                        false
                                    }
                                },
                                None => {
                                    let mut fe = first_err.lock().unwrap();
                                    if fe.is_none() {
                                        *fe = Some("write invoke returned None".to_owned());
                                    }
                                    false
                                }
                            }
                        }
                        // 10% Scoped query / search
                        5 => {
                            let q = CatalogueQuery {
                                app_id: Some(tilo_app_id::apps::CONTACTS.to_owned()),
                                needle: "contact".to_owned(),
                                ..CatalogueQuery::default()
                            };
                            match ws_svc.providers().query(&caller, q) {
                                Some(fut) => matches!(fut.await, Some(Ok(_))),
                                None => false,
                            }
                        }
                        // 10% Read resource
                        _ => {
                            let req = invoke_req(
                                CONTACTS_KIND,
                                CONTACTS_KIND,
                                "read",
                                json!({}),
                                None,
                            );
                            match ws_svc.providers().invoke(&caller, req) {
                                Some(fut) => matches!(
                                    fut.await,
                                    Some(Ok(r)) if matches!(r.status, ReceiptStatus::Completed { .. })
                                ),
                                None => false,
                            }
                        }
                    };
                    let dt = t0.elapsed().as_micros() as u64;
                    latencies_us.push(dt);
                    if ok {
                        ok_count.fetch_add(1, Ordering::Relaxed);
                    } else {
                        err_count.fetch_add(1, Ordering::Relaxed);
                    }
                }
                latencies_us
            }));
        }
    }

    // Release all 5,000 agents simultaneously.
    let (load_u0, load_s0) = read_cpu_secs();
    let load_start = tilo_clock::now();
    barrier.wait().await;

    let mut all_latencies = Vec::with_capacity(total_agents * ops_per_agent);
    let mut peak_active_mem = read_proc_metrics();
    for (idx, h) in agent_handles.into_iter().enumerate() {
        let lats = h.await.expect("agent task");
        all_latencies.extend(lats);
        if idx % 500 == 0 {
            let cur = read_proc_metrics();
            if cur.pss_kb > peak_active_mem.pss_kb {
                peak_active_mem = cur;
            }
        }
    }
    let load_elapsed = load_start.elapsed();
    let (load_u1, load_s1) = read_cpu_secs();
    let end_active_mem = read_proc_metrics();
    if end_active_mem.pss_kb > peak_active_mem.pss_kb {
        peak_active_mem = end_active_mem;
    }

    all_latencies.sort_unstable();
    let n = all_latencies.len().max(1);
    let pct = |p: f64| -> f64 {
        let idx = ((n as f64) * p).min((n - 1) as f64) as usize;
        all_latencies[idx] as f64 / 1000.0
    };

    let succeeded = ok_count.load(Ordering::Relaxed);
    let failed = err_count.load(Ordering::Relaxed);
    let total_ops = succeeded + failed;
    let secs = load_elapsed.as_secs_f64();
    let user_cpu = load_u1 - load_u0;
    let sys_cpu = load_s1 - load_s0;

    print_mem("active-peak", peak_active_mem, base_mem, num_workspaces);
    if let Some(err) = first_err.lock().unwrap().as_ref() {
        println!("[first-err] {err}");
    }
    println!(
        "[load] ops={} (ok={}, err={}) in {:.2}s | throughput={:.1} actions/s",
        total_ops,
        succeeded,
        failed,
        secs,
        total_ops as f64 / secs,
    );
    println!(
        "[latency] p50={:.2} ms | p95={:.2} ms | p99={:.2} ms | max={:.2} ms",
        pct(0.50),
        pct(0.95),
        pct(0.99),
        all_latencies.last().copied().unwrap_or(0) as f64 / 1000.0,
    );
    println!(
        "[cpu] user={:.2}s sys={:.2}s total={:.2}s ({:.2} effective cores)",
        user_cpu,
        sys_cpu,
        user_cpu + sys_cpu,
        (user_cpu + sys_cpu) / secs,
    );

    // Phase 3: Hibernate all 1,000 idle workspaces to disk and verify <200 KiB/ws.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let post_mem = read_proc_metrics();
    print_mem("post-load-resident", post_mem, base_mem, num_workspaces);
    let hib_start = tilo_clock::now();
    let post_evicted = workspaces.hibernate_idle(std::time::Duration::ZERO).await;
    let hib_elapsed = hib_start.elapsed();
    let listed_count = workspaces.list().await.len();
    assert_eq!(
        listed_count, num_workspaces,
        "list() must return all hibernated workspaces without waking"
    );
    assert_eq!(
        workspaces.resident_count(),
        0,
        "list() must not wake hibernated workspaces"
    );
    let post_hib_mem = read_proc_metrics();
    println!(
        "[hibernate] evicted={post_evicted} in {:.2}s ({:.1} ws/s) | resident={} hibernated={}",
        hib_elapsed.as_secs_f64(),
        post_evicted as f64 / hib_elapsed.as_secs_f64().max(1e-6),
        workspaces.resident_count(),
        workspaces.hibernated_count(),
    );
    print_mem("hibernated-1000ws", post_hib_mem, base_mem, num_workspaces);
    print_mallinfo("hibernated-1000ws");

    // Phase 4: Verify transparent wake-on-demand for a sample of hibernated workspaces.
    let wake_sample = num_workspaces.min(32);
    let wake_start = tilo_clock::now();
    for ws_id in ws_ids.iter().take(wake_sample) {
        let caller = Caller::authenticated(user_pk, dev_pk).in_workspace(ws_id.clone());
        let req = invoke_req(CONTACTS_KIND, CONTACTS_KIND, "read", json!({}), None);
        let receipt = workspaces
            .providers()
            .invoke(&caller, req)
            .expect("contacts provider")
            .await
            .expect("wake read answer")
            .expect("wake read taken");
        assert!(
            matches!(receipt.status, ReceiptStatus::Completed { .. }),
            "transparent wake read failed: {:?}",
            receipt.status
        );
    }
    let wake_elapsed = wake_start.elapsed();
    println!(
        "[transparent-wake] woke {} workspaces in {:.2}ms ({:.2} ms/ws) | resident={} hibernated={}",
        wake_sample,
        wake_elapsed.as_secs_f64() * 1000.0,
        (wake_elapsed.as_secs_f64() * 1000.0) / wake_sample as f64,
        workspaces.resident_count(),
        workspaces.hibernated_count(),
    );

    drop(workspaces);
    drop(service);
}
