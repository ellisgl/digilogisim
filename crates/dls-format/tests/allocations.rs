//! While a circuit runs, the simulator asks for no memory: what an
//! evaluation needs is there from the start. A part that asks each time is
//! slow, and how slow depends on how the heap happens to lie.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use dls_core::{MS, NullObserver, Simulator, Value};
use dls_format::CircuitFile;

/// The system's allocator, counting what is asked of it.
struct Counting;

static ASKED: AtomicU64 = AtomicU64::new(0);

// SAFETY: it hands everything on to the system's allocator as it is.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ASKED.fetch_add(1, Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, memory: *mut u8, layout: Layout) {
        unsafe { System.dealloc(memory, layout) }
    }

    unsafe fn realloc(&self, memory: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        ASKED.fetch_add(1, Relaxed);
        unsafe { System.realloc(memory, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The example machines, and the switch that starts those that wait for one.
const MACHINES: [(&str, Option<&str>); 16] = [
    ("sap1/sap1", None),
    ("micro6502/micro6502", None),
    ("ttl8/ttl8", None),
    ("eprommint/eprommint", None),
    ("BE-6502-SER/BE-6502-SER", None),
    ("BE-6502-SD/BE-6502-SD", None),
    ("BE-6502-LCD/BE-6502-LCD", None),
    ("mcs4/mcs4", None),
    ("i8008/i8008", None),
    ("cosmac_elf/cosmac_elf", Some("run_switch")),
    ("altair8800/altair8800", Some("run_key")),
    ("altair_cpm/altair_cpm", Some("run_key")),
    ("egl80/egl80", None),
    ("slice16/slice16", Some("run_key")),
    ("sprite80/sprite80", None),
    ("z80_stopwatch/z80_stopwatch", None),
];

#[test]
fn the_example_machines_ask_for_no_memory_while_they_run() {
    for (machine, switch) in MACHINES {
        let path = format!("{}/../../examples/{machine}.ron", env!("CARGO_MANIFEST_DIR"));
        let mut sim = Simulator::new(CircuitFile::load(path).unwrap().build().unwrap());
        sim.run_for(MS, &mut NullObserver).unwrap();
        if let Some(switch) = switch {
            let switch = sim.part(switch).unwrap();
            sim.set_input(switch, Value::from_u64(1, 1)).unwrap();
        }
        // Queues and the like grow to their size at first.
        sim.run_for(MS, &mut NullObserver).unwrap();
        let (asked, evaluations) = (ASKED.load(Relaxed), sim.stats().evaluations);
        sim.run_for(2 * MS, &mut NullObserver).unwrap();
        let asked = ASKED.load(Relaxed) - asked;
        let evaluations = sim.stats().evaluations - evaluations;
        assert!(evaluations > 1000, "{machine} runs");
        // Now and then is nothing: a terminal keeps what it is sent.
        assert!(asked * 100 < evaluations, "{machine}: {asked} times in {evaluations} evaluations");
    }
}
