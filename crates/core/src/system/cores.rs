//! A temporary Windows CPU Set preference. Never changes a hard affinity mask.

use super::{Handle, Started, created, priority::verify_launch};
use crate::{Context, Result, log, paths::Paths, session::Session};
use std::collections::BTreeMap;
use std::io::Error;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER};
use windows_sys::Win32::System::SystemInformation::{
    CpuSetInformation, GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION as Record,
    SYSTEM_CPU_SET_INFORMATION_0_0 as Cpu, SYSTEM_CPU_SET_INFORMATION_ALLOCATED, SYSTEM_CPU_SET_INFORMATION_REALTIME,
};
use windows_sys::Win32::System::Threading::{
    GetProcessAffinityMask, GetProcessDefaultCpuSets, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_LIMITED_INFORMATION, SetProcessDefaultCpuSets,
};

fn topology() -> Result<Vec<Cpu>> {
    let mut bytes = 0;
    // SAFETY: first request only the size. No handle is needed to see reservations.
    let ok = unsafe { GetSystemCpuSetInformation(null_mut(), 0, &mut bytes, null_mut(), 0) };
    if ok == 0 && Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
        return Err(Error::last_os_error()).context("Windows could not count CPU sets");
    }
    if bytes == 0 || bytes > 1024 * 1024 {
        return Err("Windows reported an unexpected CPU set buffer size".into());
    }
    let capacity = bytes;
    let mut storage = vec![Record::default(); (capacity as usize).div_ceil(size_of::<Record>())];
    // SAFETY: initialized, aligned storage for at least capacity bytes. If the topology
    // changes during the query, skip this launch rather than use partial data.
    if unsafe { GetSystemCpuSetInformation(storage.as_mut_ptr(), capacity, &mut bytes, null_mut(), 0) } == 0 {
        return Err(Error::last_os_error()).context("Windows could not list CPU sets");
    }
    let mut cpus = Vec::new();
    let mut offset = 0;
    while offset < bytes {
        if bytes > capacity || bytes - offset < size_of::<Record>() as u32 {
            return Err("Windows returned incomplete CPU set information".into());
        }
        // SAFETY: there is a whole record left, but newer Windows versions can extend
        // individual records. The next one starts at Size, not necessarily our stride.
        let record = unsafe { storage.as_ptr().cast::<u8>().add(offset as usize).cast::<Record>().read_unaligned() };
        if record.Size < size_of::<Record>() as u32 || record.Size > bytes - offset {
            return Err("Windows returned an invalid CPU set size".into());
        }
        if record.Type == CpuSetInformation {
            // SAFETY: the tag identifies this member of the union.
            cpus.push(unsafe { record.Anonymous.CpuSet });
        }
        offset += record.Size;
    }
    Ok(cpus)
}

/// Higher EfficiencyClass means faster. CoreIndex, not an even/odd bit mask,
/// identifies siblings. Leave small machines and more complex topologies alone.
fn candidates(cpus: &[Cpu], allowed: usize) -> Option<Vec<u32>> {
    let fastest = cpus.iter().map(|c| c.EfficiencyClass).max()?;
    let mut cores = BTreeMap::new();
    let mut seen = 0;
    for c in cpus {
        // SAFETY: AllFlags is the byte containing the Windows CPU Set flags.
        let flags = u32::from(unsafe { c.Anonymous1.AllFlags });
        if c.Group != 0 || c.NumaNodeIndex != 0 || flags & (SYSTEM_CPU_SET_INFORMATION_ALLOCATED | SYSTEM_CPU_SET_INFORMATION_REALTIME) != 0 {
            return None;
        }
        let bit = 1usize.checked_shl(c.LogicalProcessorIndex.into())?;
        if bit & allowed == 0 {
            continue;
        }
        seen |= bit;
        if c.EfficiencyClass == fastest {
            let entry = cores.entry(c.CoreIndex).or_insert(c);
            if c.LogicalProcessorIndex < entry.LogicalProcessorIndex {
                *entry = c;
            }
        }
    }
    if seen != allowed || cores.len() < 6 || cores.len() == allowed.count_ones() as usize {
        return None;
    }
    let mut ids: Vec<_> = cores.values().map(|c| c.Id).collect();
    ids.sort_unstable();
    Some(ids)
}

fn current(process: &Handle) -> Result<Vec<u32>> {
    // Only single-group systems are eligible. A larger external selection fails closed.
    let mut ids = [0; 64];
    let mut count = 0;
    // SAFETY: a live query handle and the full writable array.
    if unsafe { GetProcessDefaultCpuSets(process.0, ids.as_mut_ptr(), ids.len() as u32, &mut count) } == 0 {
        return Err(Error::last_os_error()).context("Windows could not check the CPU selection");
    }
    let ids = ids.get_mut(..count as usize).ok_or("Windows returned too many CPU sets")?;
    ids.sort_unstable();
    Ok(ids.to_vec())
}

pub struct CorePreference {
    player: Started,
    ids: Vec<u32>,
    allowed: usize,
    active: bool,
}

impl CorePreference {
    pub fn new(paths: &Paths, session: &Session) -> Result<Self> {
        let player = verify_launch(paths, session)?;
        // Roblox may narrow its affinity during startup. Pick from the processors
        // it actually allows when the game first comes into focus.
        Ok(Self { player, ids: Vec::new(), allowed: 0, active: false })
    }

    pub fn pid(&self) -> u32 {
        self.player.pid
    }

    /// Call only at a sample boundary or a switch. If another program has chosen
    /// CPU sets since our last change, relinquish ownership, including on shutdown.
    pub fn check(&mut self, enable: bool) -> Result<()> {
        let change = enable != self.active;
        let rights = PROCESS_QUERY_LIMITED_INFORMATION | if change { PROCESS_SET_LIMITED_INFORMATION } else { 0 };
        // SAFETY: no memory or thread access. Handle closes before returning.
        let raw = unsafe { OpenProcess(rights, 0, self.player.pid) };
        if raw.is_null() {
            let e = Error::last_os_error();
            if e.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                self.active = false;
            }
            return Err(e).context("Windows could not open Roblox for the CPU core test");
        }
        let process = Handle(raw);
        if created(process.0) != self.player.created {
            self.active = false;
            return Err("The Roblox process changed. CPU scheduling was left alone".into());
        }
        let expected = if self.active { self.ids.as_slice() } else { &[] };
        if current(&process)? != expected {
            self.active = false;
            return Err("Another program chose CPU sets for Roblox. Fastrap left them alone".into());
        }
        // Restoring the previously empty selection must still work if the mask
        // changed while we were active. No CPU set can expand a hard affinity.
        if !self.active || enable {
            let (mut allowed, mut all) = (0, 0);
            // SAFETY: both masks are writable. Affinity is only ever queried.
            if unsafe { GetProcessAffinityMask(process.0, &mut allowed, &mut all) } == 0 {
                return Err(Error::last_os_error()).context("Windows could not check CPU affinity");
            }
            if self.allowed == 0 {
                self.ids = candidates(&topology()?, allowed)
                    .ok_or("The CPU core test needs six available fast cores and an alternative CPU selection")?;
                self.allowed = allowed;
            } else if allowed != self.allowed {
                return Err("Roblox CPU affinity changed. The CPU core test stopped".into());
            }
        }
        if !change {
            return Ok(());
        }
        let ids = if enable { self.ids.as_slice() } else { &[] };
        let data = if enable { ids.as_ptr() } else { null() };
        // SAFETY: a null pointer with zero length restores the original empty selection.
        if unsafe { SetProcessDefaultCpuSets(process.0, data, ids.len() as u32) } == 0 {
            return Err(Error::last_os_error()).context("Windows could not change the Roblox CPU selection");
        }
        self.active = enable;
        if current(&process)? != ids {
            self.active = false;
            return Err("Windows did not keep the requested CPU selection".into());
        }
        Ok(())
    }
}

impl Drop for CorePreference {
    fn drop(&mut self) {
        if self.active && let Err(error) = self.check(false) {
            log::line(format!("Could not restore the original CPU selection. {error}"));
        }
    }
}

#[cfg(test)]
mod tests;
