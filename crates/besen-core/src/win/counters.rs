//! What every process has used so far, from the performance counters of Windows. Unlike a look
//! into the processes themselves, this works for services without administrator rights.

use crate::Result;
use std::{collections::HashMap, mem::MaybeUninit};
use windows::{
    Win32::{
        Foundation::E_UNEXPECTED,
        System::Performance::{
            PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
            PDH_RAW_COUNTER_ITEM_W, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
            PdhGetRawCounterArrayW, PdhOpenQueryW,
        },
    },
    core::{Error, HRESULT, PCWSTR, w},
};

/// Totals since the process has started, except for the memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    /// Processor time of all cores and the time of the measurement, both in units of 100 ns.
    pub cpu: i64,
    pub at: i64,
    /// Bytes read and written: drives, network and devices.
    pub transferred: i64,
    /// Bytes of memory that belong to this process alone.
    pub memory: i64,
}

pub struct Processes {
    query: PDH_HQUERY,
    /// Process, processor time, bytes transferred, memory.
    counters: [PDH_HCOUNTER; 4],
}

impl Drop for Processes {
    fn drop(&mut self) {
        // SAFETY: the query is open and closed only here, together with its counters.
        unsafe { PdhCloseQuery(self.query) };
    }
}

fn check(status: u32) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(Error::from(HRESULT(status as i32)).into())
    }
}

impl Processes {
    /// # Errors
    /// Fails if the performance counters are damaged or turned off.
    pub fn open() -> Result<Self> {
        let mut processes = Self {
            query: PDH_HQUERY::default(),
            counters: [PDH_HCOUNTER::default(); 4],
        };
        let mut query = PDH_HQUERY::default();
        // SAFETY: null stands for the running system, the handle is live.
        let opened = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) };
        if let Err(error) = check(opened) {
            // There is nothing to close.
            std::mem::forget(processes);
            return Err(error);
        }
        processes.query = query;
        let names = [
            w!(r"\Process(*)\ID Process"),
            w!(r"\Process(*)\% Processor Time"),
            w!(r"\Process(*)\IO Data Bytes/sec"),
            w!(r"\Process(*)\Working Set - Private"),
        ];
        for (name, counter) in names.into_iter().zip(&mut processes.counters) {
            // SAFETY: the query is open, the name is terminated and the handle is live.
            check(unsafe { PdhAddEnglishCounterW(query, name, 0, counter) })?;
        }
        Ok(processes)
    }

    /// The current values by process id.
    ///
    /// # Errors
    /// Fails if Windows does not deliver them.
    pub fn read(&self) -> Result<HashMap<u32, Usage>> {
        // SAFETY: the query is open.
        check(unsafe { PdhCollectQueryData(self.query) })?;
        let [ids, cpu, transferred, memory] = self.counters.map(values);
        let (ids, cpu, transferred, memory) = (ids?, cpu?, transferred?, memory?);
        // All four come from one snapshot and therefore have the same order.
        let same = |other: &[Value]| {
            other.len() == ids.len() && other.iter().zip(&ids).all(|(a, b)| a.name == b.name)
        };
        if !(same(&cpu) && same(&transferred) && same(&memory)) {
            return Err(Error::from(E_UNEXPECTED).into());
        }
        let mut found = HashMap::new();
        for (index, id) in ids.iter().enumerate() {
            let all = [id, &cpu[index], &transferred[index], &memory[index]];
            // The sum and the idle time are listed as process 0.
            if id.first == 0 || !all.iter().all(|value| value.valid) {
                continue;
            }
            if let Ok(process) = u32::try_from(id.first) {
                let usage = Usage {
                    cpu: cpu[index].first,
                    at: cpu[index].second,
                    transferred: transferred[index].first,
                    memory: memory[index].first,
                };
                found.insert(process, usage);
            }
        }
        Ok(found)
    }
}

struct Value {
    name: Vec<u16>,
    valid: bool,
    first: i64,
    second: i64,
}

fn values(counter: PDH_HCOUNTER) -> Result<Vec<Value>> {
    const ITEM: usize = size_of::<PDH_RAW_COUNTER_ITEM_W>();
    let (mut bytes, mut count) = (0, 0);
    // SAFETY: without a buffer the call only reports the size.
    let status = unsafe { PdhGetRawCounterArrayW(counter, &mut bytes, &mut count, None) };
    if status != PDH_MORE_DATA {
        check(status)?;
        return Ok(vec![]);
    }
    let mut buffer =
        vec![MaybeUninit::<PDH_RAW_COUNTER_ITEM_W>::zeroed(); (bytes as usize).div_ceil(ITEM)];
    // SAFETY: the buffer is aligned and at least as large as `bytes` says.
    check(unsafe {
        PdhGetRawCounterArrayW(
            counter,
            &mut bytes,
            &mut count,
            Some(buffer.as_mut_ptr().cast()),
        )
    })?;
    let read = |item: &MaybeUninit<PDH_RAW_COUNTER_ITEM_W>| {
        // SAFETY: Windows has filled in the first `count` entries. Their names are terminated and
        // lie behind them in the same buffer.
        let (item, name) = unsafe {
            let item = item.assume_init_ref();
            (item, item.szName.as_wide().to_vec())
        };
        let value = &item.RawValue;
        Value {
            name,
            valid: [PDH_CSTATUS_VALID_DATA, PDH_CSTATUS_NEW_DATA].contains(&value.CStatus),
            first: value.FirstValue,
            second: value.SecondValue,
        }
    };
    Ok(buffer.iter().take(count as usize).map(read).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentProcess, GetProcessTimes},
    };

    /// Processor time of this process in seconds, asked in another way.
    fn own_time() -> f64 {
        let [mut created, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
        // SAFETY: the pseudo handle is always valid and all four structures are live.
        unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut created,
                &mut ended,
                &mut kernel,
                &mut user,
            )
        }
        .unwrap();
        let seconds = |t: FILETIME| {
            (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) as f64 / 1e7
        };
        seconds(kernel) + seconds(user)
    }

    /// Shows that the raw values mean what `Usage` says. The process computes, writes a known
    /// amount and holds a known amount of memory. Processor time and duration must lie between
    /// two other measurements, one just inside and one just outside.
    #[test]
    fn measures_this_process() {
        let id = std::process::id();
        let processes = Processes::open().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let (outer_time, outer) = (own_time(), Instant::now());
        let before = processes.read().unwrap()[&id];
        let (inner_time, inner) = (own_time(), Instant::now());
        std::fs::write(folder.path().join("a"), vec![1u8; 20 << 20]).unwrap();
        let held = vec![7u8; 60 << 20];
        while own_time() - inner_time < 0.5 && inner.elapsed() < Duration::from_secs(30) {
            std::hint::black_box(&held);
        }
        let (least_time, least) = (own_time() - inner_time, inner.elapsed().as_secs_f64());
        let after = processes.read().unwrap()[&id];
        let (most_time, most) = (own_time() - outer_time, outer.elapsed().as_secs_f64());

        // Windows counts in steps of about 16 ms per core, other tests may use several cores.
        let between = |value: f64, least: f64, most: f64| {
            assert!(
                (least - 0.1..most + 0.1).contains(&value),
                "{least} {value} {most}"
            );
        };
        between((after.cpu - before.cpu) as f64 / 1e7, least_time, most_time);
        between((after.at - before.at) as f64 / 1e7, least, most);
        assert!(least_time >= 0.5);
        assert!(after.transferred - before.transferred >= 20 << 20);
        assert!(after.memory >= 60 << 20);
    }
}
