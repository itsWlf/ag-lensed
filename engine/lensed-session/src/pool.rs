// A pool of GPU engines that many sessions take turns on, for a host with many effect instances in one process (docs/PLUGINS.md, Engine pool).
// Each session keeps its inputs, pack cache, tracker, and layers; a render leases one engine slot, uploads the session's scene when the slot holds another, and returns the slot.
// The pool holds at most `capacity` engines, so the GPU memory of a process grows with the capacity and not with the number of sessions.
//
// Locks, in the order a thread may take them: the host's own lock of an instance, then the session's (engine/lensed-ffi), then the pool's state, then an engine slot's (session.rs EngineSlot).
// The pool's state is held only to pick or return a slot and to drop engines of slots no render holds; it is never held while a render runs or while a thread waits for a slot (the condition variable releases it).
// A thread holds at most one lease at a time, so a wait for a slot cannot wait on a slot the same thread holds.

use crate::session::{EngineHandle, Session, ViewSettings};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

// Environment variable naming the number of engines of a pool, 1 to 64.
pub const ENGINES_VAR: &str = "LENSED_ENGINES";

// The number of engines of a pool when LENSED_ENGINES is unset: wgpu reports no adapter memory to derive it from.
pub const DEFAULT_ENGINES: usize = 2;

// The largest number of engines LENSED_ENGINES may name.
pub const MAX_ENGINES: usize = 64;

// The number of engines LENSED_ENGINES names, or DEFAULT_ENGINES when it is unset, empty, or not a number from 1 to MAX_ENGINES.
pub fn capacity_from_env() -> usize {
    capacity_of(std::env::var(ENGINES_VAR).ok().as_deref())
}

// The capacity a value of LENSED_ENGINES names.
pub fn capacity_of(value: Option<&str>) -> usize {
    value.and_then(|v| v.trim().parse::<usize>().ok()).filter(|n| (1..=MAX_ENGINES).contains(n)).unwrap_or(DEFAULT_ENGINES)
}

struct Slot {
    handle: EngineHandle,
    // True while a render holds the slot.
    leased: bool,
    // The pool's clock when the slot was last returned, for least recently used order.
    used: u64,
    // The session that last rendered on the slot, whose scene the slot's engine may still hold.
    owner: Option<u64>,
}

struct State {
    slots: Vec<Slot>,
    clock: u64,
}

pub struct Pool {
    kernels: Option<PathBuf>,
    force_f16: bool,
    capacity: usize,
    state: Mutex<State>,
    freed: Condvar,
}

// One slot held by one render; dropping it returns the slot, and a drop while the thread panics also drops the slot's engine, which may be in any state.
pub struct Lease<'a> {
    pool: &'a Pool,
    index: usize,
    handle: EngineHandle,
}

impl Lease<'_> {
    pub fn handle(&self) -> &EngineHandle {
        &self.handle
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.handle.drop_engine();
        }
        let mut st = self.pool.lock();
        st.clock += 1;
        let clock = st.clock;
        let slot = &mut st.slots[self.index];
        slot.leased = false;
        slot.used = clock;
        drop(st);
        self.pool.freed.notify_one();
    }
}

impl Pool {
    // A pool of `capacity` engines (at least 1) made with these options.
    pub fn new(kernels: Option<PathBuf>, force_f16: bool, capacity: usize) -> Pool {
        Pool { kernels, force_f16, capacity: capacity.max(1), state: Mutex::new(State { slots: Vec::new(), clock: 0 }), freed: Condvar::new() }
    }

    // The pool of the process for these options, made on first use with the capacity of LENSED_ENGINES.
    pub fn shared(kernels: Option<PathBuf>, force_f16: bool) -> Arc<Pool> {
        type Pools = Vec<((Option<PathBuf>, bool), Arc<Pool>)>;
        static POOLS: Mutex<Pools> = Mutex::new(Vec::new());
        let mut pools = POOLS.lock().unwrap_or_else(|p| p.into_inner());
        let key = (kernels.clone(), force_f16);
        if let Some((_, p)) = pools.iter().find(|(k, _)| *k == key) {
            return p.clone();
        }
        let p = Arc::new(Pool::new(kernels, force_f16, capacity_from_env()));
        pools.push((key, p.clone()));
        p
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    // Leases a slot for a render of session `owner`, waiting while every slot is leased.
    // Preference: a free slot `owner` rendered on last (its engine may still hold the session's scene), then a new slot while the pool has fewer than its capacity, then the free slot returned longest ago.
    pub fn lease(&self, owner: u64) -> Lease<'_> {
        let mut st = self.lock();
        loop {
            let free = |s: &Slot| !s.leased;
            let pick = st
                .slots
                .iter()
                .position(|s| free(s) && s.owner == Some(owner))
                .or_else(|| {
                    if st.slots.len() < self.capacity {
                        // The engines of a pool share a compositor host's device, so each takes its share of the plugin budget.
                        let handle = EngineHandle::new(self.kernels.clone(), self.force_f16);
                        handle.set_budget(self.budget_of(None));
                        st.slots.push(Slot { handle, leased: false, used: 0, owner: None });
                        Some(st.slots.len() - 1)
                    } else {
                        None
                    }
                })
                .or_else(|| st.slots.iter().enumerate().filter(|(_, s)| free(s)).min_by_key(|(_, s)| s.used).map(|(i, _)| i));
            if let Some(index) = pick {
                let slot = &mut st.slots[index];
                slot.leased = true;
                slot.owner = Some(owner);
                return Lease { pool: self, index, handle: slot.handle.clone() };
            }
            st = self.freed.wait(st).unwrap_or_else(|p| p.into_inner());
        }
    }

    // Drops the engines of the slots no render holds; their sessions keep their inputs and pack caches and upload again on their next render.
    pub fn trim(&self) {
        let st = self.lock();
        for s in st.slots.iter().filter(|s| !s.leased) {
            s.handle.drop_engine();
        }
    }

    // Drops the engines of the free slots other than the one of `keep`, for a render that ran out of GPU memory.
    pub fn evict_others(&self, keep: &EngineHandle) {
        let st = self.lock();
        for s in st.slots.iter().filter(|s| !s.leased && !s.handle.same(keep)) {
            s.handle.drop_engine();
        }
    }

    // Renders `s` as session `id` on a slot of the pool.
    // The render runs inside out of memory and validation error scopes: when the GPU runs out of memory, the slot's engine and the engines of the free slots are dropped and the render runs once more, and a second failure is an error.
    // A validation error not caused by running out of memory is raised as the panic the uncaptured error handler raises (lensed_gpu::engine panic_on_gpu_errors).
    pub fn render(&self, id: u64, s: &mut Session, view: &ViewSettings, cancelled: &dyn Fn() -> bool) -> crate::Result<()> {
        let lease = self.lease(id);
        // The slot takes the memory share of the session it renders for; a share it holds already changes nothing.
        lease.handle().set_budget(self.budget_of(s.memory_share()));
        s.use_engine(lease.handle());
        let mut tries = 0;
        loop {
            tries += 1;
            // The engine is made outside the scopes, where an error raised while making it panics as before.
            s.engine_stats()?;
            let gpu = lease.handle().gpu().ok_or("the engine pool lost its engine")?;
            let (out, caught) = gpu.catch_errors(|| s.render(view, cancelled));
            drop(gpu);
            match caught.out_of_memory {
                None => {
                    if let Some(v) = caught.validation {
                        panic!("wgpu: {v}");
                    }
                    return out;
                }
                Some(oom) => {
                    // What the render left is not a picture: its layers are dropped, and the engine with every object it made.
                    s.release_layers();
                    lease.handle().drop_engine();
                    self.evict_others(lease.handle());
                    if tries >= 2 {
                        return Err(format!("the GPU ran out of memory ({oom}); lower LENSED_ENGINES or the image size"));
                    }
                }
            }
        }
    }

    // The budget setting of each engine of the pool for a host's memory share (the plugin default when None): the engines share a compositor host's device, so each takes its part of the share.
    fn budget_of(&self, share: Option<f64>) -> lensed_gpu::BudgetSetting {
        let share = share.unwrap_or_else(|| lensed_gpu::HostKind::Plugin.fraction());
        lensed_gpu::BudgetSetting { bytes: None, fraction: Some(share / self.capacity.max(1) as f64), host: lensed_gpu::HostKind::Plugin }
    }

    // The number of slots that hold an engine now.
    pub fn engines(&self) -> usize {
        self.lock().slots.iter().filter(|s| s.handle.has_engine()).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_reads_the_variable() {
        assert_eq!(capacity_of(None), DEFAULT_ENGINES);
        assert_eq!(capacity_of(Some("")), DEFAULT_ENGINES);
        assert_eq!(capacity_of(Some(" 3 ")), 3);
        assert_eq!(capacity_of(Some("0")), DEFAULT_ENGINES);
        assert_eq!(capacity_of(Some("65")), DEFAULT_ENGINES);
        assert_eq!(capacity_of(Some("two")), DEFAULT_ENGINES);
    }

    // Slots are leased without a GPU: no lease here draws, so no engine is made.
    #[test]
    fn leases_prefer_the_owner_then_new_then_oldest() {
        let pool = Pool::new(None, false, 2);
        let a = pool.lease(1);
        let b = pool.lease(2);
        assert!(!a.handle().same(b.handle()), "two leases share a slot");
        let (ha, hb) = (a.handle().clone(), b.handle().clone());
        drop(b);
        drop(a);
        // Owner 1 gets its own slot back, though slot 2 was returned longer ago.
        assert!(pool.lease(1).handle().same(&ha));
        // A third owner takes the slot returned longest ago: owner 2's, since owner 1's was returned just now.
        assert!(pool.lease(3).handle().same(&hb));
    }

    #[test]
    fn a_full_pool_waits_for_a_slot() {
        let pool = Arc::new(Pool::new(None, false, 1));
        let held = pool.lease(1);
        let other = pool.clone();
        let t = std::thread::spawn(move || {
            let l = other.lease(2);
            l.handle().clone()
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!t.is_finished(), "a lease did not wait for the only slot");
        let h = held.handle().clone();
        drop(held);
        assert!(t.join().unwrap().same(&h));
    }
}
