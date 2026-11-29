//! Cores of their own for what is measured on a shared machine: `cargo headless` and
//! `cargo measure`.
//!
//! On a builder many agents share, a timing taken on whatever core the kernel picks varies with
//! everything else that runs there: an app's open time or a frame's draw measured on one commit
//! moved between runs by up to ten times. A machine that keeps cores free for measuring names them
//! in `/etc/tilo-measure-cpus`, or a run in `TILO_MEASURE_CPUS`: a cpuset list such as
//! `160-191,352-383`, which the machine keeps everything else off. This splits those CPUs into slots of whole physical cores, both hyper-threads of
//! each, so one run's work never shares a core with another's. A run takes a free slot, waiting
//! while every slot is taken rather than doubling up, pins itself and what it starts there, and
//! holds the slot until it ends. Without the variable nothing is pinned.

use std::fs::File;
use std::process::{Command, ExitCode};
use std::time::Duration;

const CPUS: &str = "TILO_MEASURE_CPUS";
/// Where a machine names its measuring CPUs, for every session on it, however it was started.
const CPUS_FILE: &str = "/etc/tilo-measure-cpus";
/// Physical cores per slot: a session, its daemon and a few apps.
const SLOT_CORES: &str = "TILO_MEASURE_SLOT_CORES";
const DEFAULT_SLOT_CORES: usize = 4;

/// A slot this process holds until it ends: its CPUs, and the lock that says it is taken.
pub struct Slot {
    pub cpus: String,
    _lock: advisory_lock::FileLock,
}

/// Take a free slot and pin this process to it, so what it starts runs there too. `None` where
/// the machine names no CPUs for measuring.
pub fn pin() -> Result<Option<Slot>, String> {
    let Some(list) = std::env::var(CPUS)
        .or_else(|_| std::fs::read_to_string(CPUS_FILE))
        .ok()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
    else {
        return Ok(None);
    };
    let cpus = parse_cpus(&list).ok_or_else(|| format!("{CPUS}={list:?} is not a CPU list"))?;
    let per_slot = match std::env::var(SLOT_CORES) {
        Ok(n) => n
            .trim()
            .parse()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("{SLOT_CORES}={n:?} is not a count of cores"))?,
        Err(_) => DEFAULT_SLOT_CORES,
    };
    let slots = slots(&cpus, per_slot, core_of);
    let mut said = false;
    let slot = loop {
        if let Some(slot) = slots.iter().enumerate().find_map(|(i, cpus)| take(i, cpus)) {
            break slot;
        }
        if !said {
            eprintln!(
                "tilo-local: all {} measuring slots ({list}) are taken; waiting for one",
                slots.len()
            );
            said = true;
        }
        std::thread::sleep(Duration::from_secs(1));
    };
    // `taskset -a -p` sets every thread of this process; what it starts after inherits the set.
    let pinned = Command::new("taskset")
        .args(["-a", "-p", "-c", &slot.cpus])
        .arg(std::process::id().to_string())
        .stdout(std::process::Stdio::null())
        .status()
        .map_err(|error| format!("could not run taskset to pin to {}: {error}", slot.cpus))?;
    if !pinned.success() {
        return Err(format!("taskset could not pin this run to {}", slot.cpus));
    }
    eprintln!("tilo-local: measuring on CPUs {}", slot.cpus);
    Ok(Some(slot))
}

/// `cargo measure COMMAND...`: run a command on a slot of its own, and exit as it does.
pub fn main(args: &[String]) -> Result<ExitCode, String> {
    let Some((program, rest)) = args.split_first() else {
        return Err("cargo measure runs a command: cargo measure COMMAND [ARGS...]".into());
    };
    let slot = pin()?;
    if slot.is_none() {
        eprintln!(
            "tilo-local: this machine keeps no CPUs for measuring ({CPUS_FILE}); running unpinned"
        );
    }
    let status = Command::new(program)
        .args(rest)
        .status()
        .map_err(|error| format!("could not run {program}: {error}"))?;
    Ok(status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .map_or(ExitCode::FAILURE, ExitCode::from))
}

/// Slot `i`'s lock, if no other run holds it. The lock files are shared by everyone on the
/// machine, so one person's file may be read-only to another: a read-only open locks as well.
fn take(i: usize, cpus: &[usize]) -> Option<Slot> {
    let path = std::env::temp_dir().join(format!("tilo-measure-slot-{i}"));
    let file = advisory_lock::open_lock_file(&path)
        .or_else(|_| File::open(&path))
        .ok()?;
    let lock = advisory_lock::FileLock::try_exclusive(file).ok()?;
    Some(Slot {
        cpus: show_cpus(cpus),
        _lock: lock,
    })
}

/// `cpus` in slots of `per_slot` whole cores, `core` naming each CPU's core. A last slot with
/// fewer cores is kept; a CPU whose other hyper-thread is not in the list makes a core of its own.
fn slots(cpus: &[usize], per_slot: usize, core: impl Fn(usize) -> usize) -> Vec<Vec<usize>> {
    let mut cores: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut sorted = cpus.to_vec();
    sorted.sort_unstable_by_key(|&c| (core(c), c));
    sorted.dedup();
    for c in sorted {
        match cores.last_mut() {
            Some((k, members)) if *k == core(c) => members.push(c),
            _ => cores.push((core(c), vec![c])),
        }
    }
    cores
        .chunks(per_slot)
        .map(|chunk| {
            let mut slot: Vec<usize> = chunk.iter().flat_map(|(_, m)| m.iter().copied()).collect();
            slot.sort_unstable();
            slot
        })
        .collect()
}

/// CPU `cpu`'s physical core: the lowest CPU of its core (`core_cpus_list`), or itself where the
/// machine doesn't say.
fn core_of(cpu: usize) -> usize {
    std::fs::read_to_string(format!(
        "/sys/devices/system/cpu/cpu{cpu}/topology/core_cpus_list"
    ))
    .ok()
    .and_then(|l| parse_cpus(&l))
    .and_then(|s| s.into_iter().min())
    .unwrap_or(cpu)
}

/// The CPUs of a cpuset list: `0-3,8,10-11`.
fn parse_cpus(list: &str) -> Option<Vec<usize>> {
    let mut cpus = Vec::new();
    for r in list.trim().split(',').filter(|r| !r.is_empty()) {
        let (a, b) = r.split_once('-').unwrap_or((r, r));
        let (a, b) = (
            a.trim().parse::<usize>().ok()?,
            b.trim().parse::<usize>().ok()?,
        );
        if a > b {
            return None;
        }
        cpus.extend(a..=b);
    }
    (!cpus.is_empty()).then_some(cpus)
}

/// `parse_cpus`'s inverse, in ranges.
fn show_cpus(cpus: &[usize]) -> String {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for &c in cpus {
        match ranges.last_mut() {
            Some((_, end)) if end.checked_add(1) == Some(c) => *end = c,
            _ => ranges.push((c, c)),
        }
    }
    ranges
        .iter()
        .map(|&(a, b)| {
            if a == b {
                a.to_string()
            } else {
                format!("{a}-{b}")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A builder's measuring CPUs, 160-191 and their other hyper-threads 352-383, make eight
    /// slots of four whole cores: each slot holds both threads of its cores and no other slot's.
    #[test]
    fn slots_are_whole_cores() {
        let cpus = parse_cpus("160-191,352-383").unwrap();
        let builder = slots(&cpus, 4, |c| c % 192);
        assert_eq!(builder.len(), 8);
        assert_eq!(show_cpus(&builder[0]), "160-163,352-355");
        assert_eq!(show_cpus(&builder[7]), "188-191,380-383");
        let odd = slots(&parse_cpus("0-4").unwrap(), 2, |c| c);
        assert_eq!(odd, [vec![0, 1], vec![2, 3], vec![4]]);
        assert!(parse_cpus("3-1").is_none() && parse_cpus("a").is_none());
    }

    /// Two runs never hold one slot: the second takes the next.
    #[test]
    fn a_held_slot_is_not_taken_again() {
        let i = 1000 + std::process::id() as usize;
        let first = take(i, &[0, 1]).unwrap();
        assert!(take(i, &[0, 1]).is_none());
        drop(first);
        assert!(take(i, &[0, 1]).is_some());
        let _ = std::fs::remove_file(std::env::temp_dir().join(format!("tilo-measure-slot-{i}")));
    }
}
