//! Looks after the processes that show websites: their network connections and their end.

use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::time::Duration;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6TABLE_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_CONNECTIONS,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};

const WEB_PROCESS: &str = "msedgewebview2.exe";

/// Remote addresses, other than this computer, that processes started by this one are
/// connected to. `None` if Windows would not say.
pub fn outside_connections() -> Option<Vec<String>> {
    let ours = web_processes()?;
    let mut outside = Vec::new();
    let v4 = table(AF_INET.0 as u32)?;
    let v6 = table(AF_INET6.0 as u32)?;
    // The rows follow a count, as the structures' trailing arrays say.
    unsafe {
        let head = v4.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
        let rows = std::slice::from_raw_parts((&raw const (*head).table).cast(), (*head).dwNumEntries as usize);
        let rows: &[windows::Win32::NetworkManagement::IpHelper::MIB_TCPROW_OWNER_PID] = rows;
        for row in rows.iter().filter(|row| ours.contains(&row.dwOwningPid)) {
            let address = Ipv4Addr::from(u32::from_be(row.dwRemoteAddr));
            if !address.is_loopback() && !address.is_unspecified() {
                outside.push(address.to_string());
            }
        }
        let head = v6.as_ptr().cast::<MIB_TCP6TABLE_OWNER_PID>();
        let rows = std::slice::from_raw_parts((&raw const (*head).table).cast(), (*head).dwNumEntries as usize);
        let rows: &[windows::Win32::NetworkManagement::IpHelper::MIB_TCP6ROW_OWNER_PID] = rows;
        for row in rows.iter().filter(|row| ours.contains(&row.dwOwningPid)) {
            let address = std::net::Ipv6Addr::from(row.ucRemoteAddr);
            if !address.is_loopback() && !address.is_unspecified() {
                outside.push(address.to_string());
            }
        }
    }
    outside.sort();
    outside.dedup();
    Some(outside)
}

/// The system's list of TCP connections, in memory aligned for its structures.
fn table(family: u32) -> Option<Vec<u64>> {
    let mut size = 0u32;
    unsafe { GetExtendedTcpTable(None, &mut size, false, family, TCP_TABLE_OWNER_PID_CONNECTIONS, 0) };
    for _ in 0..5 {
        // It may have grown since its size was asked for.
        let mut memory = vec![0u64; size as usize / 8 + 64];
        size = (memory.len() * 8) as u32;
        let result = unsafe {
            GetExtendedTcpTable(Some(memory.as_mut_ptr().cast()), &mut size, false, family, TCP_TABLE_OWNER_PID_CONNECTIONS, 0)
        };
        if result == 0 {
            return Some(memory);
        }
    }
    None
}

/// Waits for the processes that showed websites to end, and ends those that do not. Until then
/// they hold on to the files of the websites. Call it only when no page is open.
pub fn end_web_processes(patience: Duration) {
    let waiting = std::time::Instant::now();
    loop {
        let left = web_processes().unwrap_or_default();
        if left.is_empty() {
            return;
        }
        if waiting.elapsed() < patience {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        for id in left {
            unsafe {
                if let Ok(process) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, id) {
                    let _ = TerminateProcess(process, 0);
                    WaitForSingleObject(process, 1000);
                    let _ = CloseHandle(process);
                }
            }
        }
        return;
    }
}

/// The WebView2 processes this one started. Another persona's browser and its pages are not among
/// them, though it may have been started from here.
fn web_processes() -> Option<HashSet<u32>> {
    let root = std::process::id();
    let mut parents = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let length = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..length]).eq_ignore_ascii_case(WEB_PROCESS) {
                parents.push((entry.th32ProcessID, entry.th32ParentProcessID));
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    let mut found = HashSet::new();
    let mut waiting = vec![root];
    while let Some(parent) = waiting.pop() {
        for (id, _) in parents.iter().filter(|(id, p)| *p == parent && *id != root) {
            if found.insert(*id) {
                waiting.push(*id);
            }
        }
    }
    Some(found)
}
