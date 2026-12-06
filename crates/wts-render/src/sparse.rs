//! Sparse buffers: the address range is fixed at creation and memory is bound
//! page by page as data arrives (`docs/vram.md`). The mesh arrays use them, so
//! their capacity costs nothing until it is filled and no growth copies them.
//!
//! Standard Vulkan sparse binding (`sparseBinding` + `sparseResidencyBuffer`,
//! `vkQueueBindSparse`); see the Vulkan specification, chapter "Sparse Resources".
//!
//! Nothing here waits for the GPU. A bind is queued by [`Ctx::sparse_commit`] or
//! [`Ctx::sparse_trim`], handed to the driver in one call by [`Ctx::sparse_flush`],
//! and the next submit waits on the semaphore that call signals
//! ([`Ctx::sparse_take_wait`]), so uploads and draws run after the binding is in
//! effect. Waiting for each bind on the CPU instead cost 7 ms a bind on a shared GPU.
//! Memory taken from a page is freed by [`Ctx::sparse_settle`], once a submit
//! that ran after the unbind has finished.

use anyhow::{Result, anyhow, bail};
use ash::vk;
use ash::vk::Handle;

use crate::ctx::Ctx;

/// Bytes of one page: the step in which memory comes and goes.
pub const SPARSE_PAGE: u64 = 32 << 20;

pub struct SparseBuf {
    pub buf: vk::Buffer,
    /// Bytes memory can be bound to (the buffer's size, rounded up by the driver).
    pub size: u64,
    mem_type: u32,
    /// One entry per page; null while the page has no memory.
    pages: Vec<vk::DeviceMemory>,
    /// Pages found wholly unused at the last [`Ctx::sparse_trim`].
    idle: Vec<bool>,
    tag: u16,
    name: String,
    pub committed_pages: u32,
    /// The most pages committed at once.
    pub peak_pages: u32,
    /// Pages given memory so far, and the time `vkAllocateMemory` took for them.
    pub pages_made: u32,
    pub alloc_ms: f64,
    pub worst_alloc_ms: f64,
    /// Bytes handed back by [`Ctx::sparse_trim`] so far.
    pub trimmed: u64,
}

impl SparseBuf {
    fn page_bytes(&self, p: usize) -> u64 {
        SPARSE_PAGE.min(self.size - p as u64 * SPARSE_PAGE)
    }

    fn has(&self, p: usize) -> bool {
        self.pages[p] != vk::DeviceMemory::null()
    }

    pub fn committed_bytes(&self) -> u64 {
        (0..self.pages.len()).filter(|&p| self.has(p)).map(|p| self.page_bytes(p)).sum()
    }

    pub fn peak_bytes(&self) -> u64 {
        (u64::from(self.peak_pages) * SPARSE_PAGE).min(self.size)
    }
}

/// Binds on their way to the driver, and what waits for them.
#[derive(Default)]
pub struct SparseQueue {
    /// Queued binds, in the order they were asked for.
    pending: Vec<(vk::Buffer, vk::SparseMemoryBind)>,
    /// `pending` sorted by buffer, for the call.
    scratch: Vec<vk::SparseMemoryBind>,
    /// Signalled by the last bind call; no submit or later bind call waits on it yet.
    signal: Option<vk::Semaphore>,
    /// Semaphores a later bind call waited on, until a submit follows the chain.
    sem_flushed: Vec<vk::Semaphore>,
    /// Semaphores a submit (or a bind call before it) waited on: free once that submit is done.
    sem_submitted: Vec<vk::Semaphore>,
    sem_free: Vec<vk::Semaphore>,
    /// Memory of unbound pages, by how far its unbind has come: queued, handed to
    /// the driver, followed by a submit.
    dead_pending: Vec<vk::DeviceMemory>,
    dead_flushed: Vec<vk::DeviceMemory>,
    dead_submitted: Vec<vk::DeviceMemory>,
    /// Thread that calls `vkFreeMemory` on pages that are safe to free. The call took 1.2 ms a
    /// page on average and up to 59 ms on a shared GPU, so it stays off the main thread.
    freer: Option<(std::sync::mpsc::Sender<vk::DeviceMemory>, std::thread::JoinHandle<()>)>,
    /// Microseconds that thread has spent in `vkFreeMemory`.
    pub free_us: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// `vkQueueBindSparse` calls so far, and the time they took on the calling thread.
    pub calls: u32,
    pub call_ms: f64,
    pub worst_call_ms: f64,
}

impl SparseQueue {
    /// Frees everything. Only with the device idle.
    pub(crate) fn destroy(&mut self, device: &ash::Device) {
        if let Some((tx, thread)) = self.freer.take() {
            drop(tx);
            let _ = thread.join();
        }
        unsafe {
            for s in self.signal.take().into_iter().chain(self.sem_flushed.drain(..)).chain(self.sem_submitted.drain(..)).chain(self.sem_free.drain(..)) {
                device.destroy_semaphore(s, None);
            }
            for m in self.dead_pending.drain(..).chain(self.dead_flushed.drain(..)).chain(self.dead_submitted.drain(..)) {
                device.free_memory(m, None);
            }
        }
    }
}

impl Ctx {
    /// A sparse buffer of `size` bytes with no memory yet. Only when `self.sparse`.
    pub fn sparse_buffer(&mut self, size: u64, usage: vk::BufferUsageFlags, name: &str) -> Result<SparseBuf> {
        if !self.sparse {
            bail!("{}: no sparse buffers", self.name);
        }
        let info = vk::BufferCreateInfo::default().size(size).usage(usage).flags(vk::BufferCreateFlags::SPARSE_BINDING | vk::BufferCreateFlags::SPARSE_RESIDENCY);
        let buf = unsafe { self.device.create_buffer(&info, None)? };
        let req = unsafe { self.device.get_buffer_memory_requirements(buf) };
        let mem = unsafe { self.instance.get_physical_device_memory_properties(self.pdev) };
        let fits = |i: u32, avoid: vk::MemoryPropertyFlags| {
            let f = mem.memory_types[i as usize].property_flags;
            req.memory_type_bits & (1 << i) != 0 && f.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL) && !f.intersects(avoid)
        };
        let mem_type = (0..mem.memory_type_count).find(|&i| fits(i, vk::MemoryPropertyFlags::HOST_VISIBLE)).or_else(|| (0..mem.memory_type_count).find(|&i| fits(i, vk::MemoryPropertyFlags::empty())));
        let Some(mem_type) = mem_type.filter(|_| SPARSE_PAGE % req.alignment.max(1) == 0) else {
            unsafe { self.device.destroy_buffer(buf, None) };
            bail!("{name}: no device memory type for a sparse buffer (alignment {})", req.alignment);
        };
        let pages = req.size.div_ceil(SPARSE_PAGE) as usize;
        let tag = self.tag_index(name);
        Ok(SparseBuf {
            buf,
            size: req.size,
            mem_type,
            pages: vec![vk::DeviceMemory::null(); pages],
            idle: vec![false; pages],
            tag,
            name: name.into(),
            committed_pages: 0,
            peak_pages: 0,
            pages_made: 0,
            alloc_ms: 0.0,
            worst_alloc_ms: 0.0,
            trimmed: 0,
        })
    }

    /// Gives memory to every page that bytes `offset..offset + bytes` touch and
    /// that has none. The binding takes effect before the next submit runs.
    pub fn sparse_commit(&mut self, b: &mut SparseBuf, offset: u64, bytes: u64) -> Result<()> {
        if bytes == 0 {
            return Ok(());
        }
        let (first, last) = ((offset / SPARSE_PAGE) as usize, ((offset + bytes - 1) / SPARSE_PAGE) as usize);
        if last >= b.pages.len() {
            bail!("{}: bytes {offset}..{} are past the sparse buffer's {}", b.name, offset + bytes, b.size);
        }
        b.idle[first..=last].fill(false);
        if (first..=last).all(|p| b.has(p)) {
            return Ok(());
        }
        wts_trace::zone!("sparse commit");
        let started = std::time::Instant::now();
        let queued = self.sparse_q.pending.len();
        for p in first..=last {
            if b.has(p) {
                continue;
            }
            let size = b.page_bytes(p);
            match unsafe { self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(size).memory_type_index(b.mem_type), None) } {
                Ok(memory) => self.sparse_q.pending.push((b.buf, vk::SparseMemoryBind::default().resource_offset(p as u64 * SPARSE_PAGE).size(size).memory(memory))),
                Err(e) => {
                    // Hand back what this call took; the pages stay as they were.
                    for (_, bind) in self.sparse_q.pending.drain(queued..) {
                        unsafe { self.device.free_memory(bind.memory, None) };
                    }
                    return Err(anyhow!("{}: {size} bytes of video memory for page {p}: {e}", b.name));
                }
            }
        }
        for i in queued..self.sparse_q.pending.len() {
            let bind = self.sparse_q.pending[i].1;
            b.pages[(bind.resource_offset / SPARSE_PAGE) as usize] = bind.memory;
            self.tag_add_to(b.tag, bind.size);
            self.sparse_bytes += bind.size;
            b.committed_pages += 1;
            b.pages_made += 1;
        }
        b.peak_pages = b.peak_pages.max(b.committed_pages);
        let ms = started.elapsed().as_secs_f64() * 1e3;
        b.alloc_ms += ms;
        b.worst_alloc_ms = b.worst_alloc_ms.max(ms);
        Ok(())
    }

    /// Takes the memory back from pages that hold no data. `unused(first_byte,
    /// bytes)` says whether a byte range holds none. A page goes only when it was
    /// unused at the call before as well, so nothing the GPU was told in between
    /// still points into it; the first `keep` such pages stay for the next
    /// arrivals. Call [`Ctx::sparse_flush`] before the next commit. Returns the
    /// bytes handed back.
    pub fn sparse_trim(&mut self, b: &mut SparseBuf, keep: usize, unused: impl Fn(u64, u64) -> bool) -> u64 {
        let (mut spare, mut bytes) = (0usize, 0u64);
        for p in 0..b.pages.len() {
            if !b.has(p) {
                continue;
            }
            let size = b.page_bytes(p);
            let is_unused = unused(p as u64 * SPARSE_PAGE, size);
            if is_unused && b.idle[p] {
                spare += 1;
                if spare > keep {
                    self.sparse_q.pending.push((b.buf, vk::SparseMemoryBind::default().resource_offset(p as u64 * SPARSE_PAGE).size(size)));
                    self.sparse_q.dead_pending.push(b.pages[p]);
                    b.pages[p] = vk::DeviceMemory::null();
                    b.idle[p] = false;
                    b.committed_pages -= 1;
                    self.tag_sub(b.tag, size);
                    self.sparse_bytes -= size;
                    bytes += size;
                    continue;
                }
            }
            b.idle[p] = is_unused;
        }
        b.trimmed += bytes;
        bytes
    }

    /// Hands the queued binds to the driver in one call. It runs after the call
    /// before it and signals a semaphore for the next submit to wait on.
    pub fn sparse_flush(&mut self) -> Result<()> {
        if self.sparse_q.pending.is_empty() {
            return Ok(());
        }
        wts_trace::zone!("sparse bind");
        let started = std::time::Instant::now();
        let q = &mut self.sparse_q;
        // Stable: binds of one buffer keep their order.
        q.pending.sort_by_key(|(buf, _)| buf.as_raw());
        q.scratch.clear();
        q.scratch.extend(q.pending.iter().map(|(_, bind)| *bind));
        let mut infos = [vk::SparseBufferMemoryBindInfo::default(); 16];
        let (mut n, mut i) = (0usize, 0usize);
        while i < q.pending.len() {
            let buf = q.pending[i].0;
            let run = q.pending[i..].iter().take_while(|(b, _)| *b == buf).count();
            if n == infos.len() {
                bail!("sparse binds for more than {} buffers in one call", infos.len());
            }
            infos[n] = vk::SparseBufferMemoryBindInfo::default().buffer(buf).binds(&q.scratch[i..i + run]);
            n += 1;
            i += run;
        }
        let signal = match q.sem_free.pop() {
            Some(s) => s,
            None => unsafe { self.device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)? },
        };
        let (wait, signals) = (q.signal, [signal]);
        let mut info = vk::BindSparseInfo::default().buffer_binds(&infos[..n]).signal_semaphores(&signals);
        if let Some(w) = wait.as_ref() {
            info = info.wait_semaphores(std::slice::from_ref(w));
        }
        if let Err(e) = unsafe { self.device.queue_bind_sparse(self.queue, &[info], vk::Fence::null()) } {
            q.sem_free.push(signal);
            bail!("vkQueueBindSparse: {e}");
        }
        q.pending.clear();
        q.sem_flushed.extend(wait);
        q.signal = Some(signal);
        q.dead_flushed.append(&mut q.dead_pending);
        let ms = started.elapsed().as_secs_f64() * 1e3;
        q.calls += 1;
        q.call_ms += ms;
        q.worst_call_ms = q.worst_call_ms.max(ms);
        Ok(())
    }

    /// The semaphore the submit about to be made must wait on, when binds were
    /// handed to the driver since the submit before. Call [`Ctx::sparse_flush`] first.
    pub fn sparse_take_wait(&mut self) -> Option<vk::Semaphore> {
        let q = &mut self.sparse_q;
        let s = q.signal.take()?;
        q.sem_submitted.push(s);
        q.sem_submitted.append(&mut q.sem_flushed);
        q.dead_submitted.append(&mut q.dead_flushed);
        Some(s)
    }

    /// After the last submit has finished: frees the memory of pages unbound
    /// before it and takes its semaphores back.
    pub fn sparse_settle(&mut self) {
        let q = &mut self.sparse_q;
        q.sem_free.append(&mut q.sem_submitted);
        if q.dead_submitted.is_empty() {
            return;
        }
        if q.freer.is_none() {
            let (tx, rx) = std::sync::mpsc::channel::<vk::DeviceMemory>();
            let (device, us) = (self.device.clone(), q.free_us.clone());
            let thread = std::thread::Builder::new().name("sparse page free".into()).spawn(move || {
                for m in rx {
                    let t = std::time::Instant::now();
                    // No other thread holds this memory: it is unbound and the submit after the unbind is done.
                    unsafe { device.free_memory(m, None) };
                    us.fetch_add(t.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
                }
            });
            match thread {
                Ok(thread) => q.freer = Some((tx, thread)),
                Err(_) => {
                    for m in q.dead_submitted.drain(..) {
                        unsafe { self.device.free_memory(m, None) };
                    }
                    return;
                }
            }
        }
        if let Some((tx, _)) = &q.freer {
            for m in q.dead_submitted.drain(..) {
                let _ = tx.send(m);
            }
        }
    }

    /// Only with the device idle.
    pub fn free_sparse(&mut self, b: SparseBuf) {
        // A bind still queued for this buffer never reaches the driver; its memory goes with the pages below.
        self.sparse_q.pending.retain(|(buf, _)| *buf != b.buf);
        unsafe { self.device.destroy_buffer(b.buf, None) };
        for p in 0..b.pages.len() {
            if b.has(p) {
                unsafe { self.device.free_memory(b.pages[p], None) };
                self.tag_sub(b.tag, b.page_bytes(p));
                self.sparse_bytes -= b.page_bytes(p);
            }
        }
    }
}
