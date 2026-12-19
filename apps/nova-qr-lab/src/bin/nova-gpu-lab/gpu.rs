//! Única parte del laboratorio que habla con Direct3D 12 y DXGI. Solo crea y usa recursos **de este
//! proceso**: búferes en la memoria de la tarjeta, y copias entre ellos para que cuenten como usados.

use std::ffi::c_void;

use nova_gpulab::model::{AdapterInfo, Budget, SegmentBudget};
use nova_gpulab::pressure::GpuMemory;
use nova_gpulab::safety::StopReason;
use nova_gpulab::MB;
use nova_memory::gpu::Luid;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

/// Cada reserva se divide en búferes de este tamaño como máximo.
const BLOCK: u64 = 64 * MB;
/// Lo que se copia de cada búfer para usarlo.
const TOUCH: u64 = MB;
/// Si la tarjeta no termina una copia pequeña en este tiempo, se da por perdida.
const FENCE_TIMEOUT_MS: u32 = 5_000;

fn factory() -> windows::core::Result<IDXGIFactory4> {
    // SAFETY: llamada estándar sin punteros propios.
    unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
}

pub fn adapters() -> windows::core::Result<Vec<AdapterInfo>> {
    let f = factory()?;
    let mut out = Vec::new();
    for index in 0.. {
        // SAFETY: interfaces COM válidas mientras viven `f` y `a`.
        unsafe {
            let Ok(a) = f.EnumAdapters1(index) else { break };
            let d = a.GetDesc1()?;
            let len = d.Description.iter().position(|c| *c == 0).unwrap_or(d.Description.len());
            // DXGI solo da la versión del controlador al preguntar por la interfaz de D3D10/11.
            let driver = a.CheckInterfaceSupport(&IDXGIDevice::IID).ok().map(|v| {
                let v = v as u64;
                format!("{}.{}.{}.{}", v >> 48, (v >> 32) & 0xFFFF, (v >> 16) & 0xFFFF, v & 0xFFFF)
            });
            out.push(AdapterInfo {
                index,
                name: String::from_utf16_lossy(&d.Description[..len]),
                luid: Luid { high: d.AdapterLuid.HighPart as u32, low: d.AdapterLuid.LowPart },
                vendor_id: d.VendorId,
                device_id: d.DeviceId,
                dedicated_video_memory: d.DedicatedVideoMemory as u64,
                shared_system_memory: d.SharedSystemMemory as u64,
                driver,
                software: d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
            });
        }
    }
    Ok(out)
}

pub struct Adapter(IDXGIAdapter3);

impl Adapter {
    pub fn open(luid: Luid) -> windows::core::Result<Self> {
        let id = windows::Win32::Foundation::LUID { LowPart: luid.low, HighPart: luid.high as i32 };
        // SAFETY: LUID por valor; la interfaz devuelta es propia.
        Ok(Self(unsafe { factory()?.EnumAdapterByLuid(id)? }))
    }

    /// Presupuesto y uso **de este proceso** en el nodo 0.
    pub fn budget(&self) -> Option<Budget> {
        let seg = |g| {
            let mut i = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            // SAFETY: estructura local del tipo que pide DXGI.
            unsafe { self.0.QueryVideoMemoryInfo(0, g, &mut i) }.ok()?;
            Some(SegmentBudget {
                budget: i.Budget,
                current_usage: i.CurrentUsage,
                available_for_reservation: i.AvailableForReservation,
                current_reservation: i.CurrentReservation,
            })
        };
        Some(Budget { local: seg(DXGI_MEMORY_SEGMENT_GROUP_LOCAL)?, non_local: seg(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL)? })
    }
}

/// Dispositivo con una cola y una lista de órdenes; todo síncrono.
pub struct Device {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    event: HANDLE,
    next: u64,
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: evento creado por CreateEventW y cerrado una sola vez.
        unsafe {
            let _ = CloseHandle(self.event);
        }
    }
}

impl Device {
    pub fn new(a: &Adapter) -> windows::core::Result<Self> {
        // SAFETY: creación estándar; cada objeto queda en manos de su contador de referencias.
        unsafe {
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(&a.0, D3D_FEATURE_LEVEL_11_0, &mut device)?;
            let device = device.ok_or_else(windows::core::Error::empty)?;
            let queue =
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })?;
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
            list.Close()?;
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let event = CreateEventW(None, false, false, PCWSTR::null())?;
            Ok(Self { device, queue, allocator, list, fence, event, next: 0 })
        }
    }

    /// Búfer propio en el tipo de memoria pedido.
    pub fn buffer(&self, bytes: u64, heap: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES) -> windows::core::Result<ID3D12Resource> {
        let props = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut r: Option<ID3D12Resource> = None;
        // SAFETY: descriptores locales válidos durante la llamada.
        unsafe { self.device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut r)? };
        r.ok_or_else(windows::core::Error::empty)
    }

    pub fn video(&self, bytes: u64) -> windows::core::Result<ID3D12Resource> {
        self.buffer(bytes, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON)
    }

    /// Sube la prioridad de residencia de un recurso propio: ante la falta de espacio, Windows
    /// prefiere mover antes lo de prioridad normal.
    fn raise_priority(&self, r: &ID3D12Resource) -> windows::core::Result<()> {
        let d: ID3D12Device1 = self.device.cast()?;
        let page: ID3D12Pageable = r.cast()?;
        // SAFETY: un elemento en cada lista, ambos locales.
        unsafe { d.SetResidencyPriority(1, &Some(page), &D3D12_RESIDENCY_PRIORITY_HIGH) }
    }

    /// Copias `(destino, desplazamiento, origen, desplazamiento, bytes)`; espera a que terminen.
    pub fn copy(&mut self, ops: &[(&ID3D12Resource, u64, &ID3D12Resource, u64, u64)]) -> Result<(), StopReason> {
        self.submit(ops).map_err(|e| self.explain(e))?;
        // SAFETY: espera sobre un evento propio que la valla señala.
        let w = unsafe {
            self.fence.SetEventOnCompletion(self.next, self.event).map_err(|e| self.explain(e))?;
            WaitForSingleObject(self.event, FENCE_TIMEOUT_MS)
        };
        if w != WAIT_OBJECT_0 {
            return Err(StopReason::DeviceLost("la tarjeta no respondió a tiempo".into()));
        }
        self.alive()
    }

    fn submit(&mut self, ops: &[(&ID3D12Resource, u64, &ID3D12Resource, u64, u64)]) -> windows::core::Result<()> {
        // SAFETY: los recursos viven hasta que termina la espera de `copy`. Los búferes en estado
        // COMMON pasan solos a origen o destino de copia y vuelven a COMMON al terminar la lista.
        unsafe {
            self.allocator.Reset()?;
            self.list.Reset(&self.allocator, None)?;
            for (dst, d, src, s, n) in ops {
                self.list.CopyBufferRegion(*dst, *d, *src, *s, *n);
            }
            self.list.Close()?;
            self.queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
            self.next += 1;
            self.queue.Signal(&self.fence, self.next)
        }
    }

    /// Error si Windows quitó o reinició el dispositivo.
    pub fn alive(&self) -> Result<(), StopReason> {
        // SAFETY: consulta sin parámetros.
        unsafe { self.device.GetDeviceRemovedReason() }.map_err(|e| StopReason::DeviceLost(e.to_string()))
    }

    pub fn explain(&self, e: windows::core::Error) -> StopReason {
        self.alive().err().unwrap_or_else(|| StopReason::AllocationFailed(e.to_string()))
    }
}

/// Memoria experimental: búferes propios que se sueltan todos a la vez.
pub struct VideoBlocks {
    dev: Device,
    scratch: ID3D12Resource,
    blocks: Vec<(ID3D12Resource, u64)>,
}

impl VideoBlocks {
    pub fn new(a: &Adapter) -> windows::core::Result<Self> {
        let dev = Device::new(a)?;
        let scratch = dev.video(TOUCH)?;
        Ok(Self { dev, scratch, blocks: vec![] })
    }
}

impl GpuMemory for VideoBlocks {
    fn allocate(&mut self, bytes: u64) -> Result<(), StopReason> {
        let mut left = bytes;
        while left > 0 {
            let n = left.min(BLOCK);
            let r = self.dev.video(n).and_then(|r| self.dev.raise_priority(&r).map(|()| r)).map_err(|e| self.dev.explain(e))?;
            self.blocks.push((r, n));
            left -= n;
        }
        Ok(())
    }

    fn touch(&mut self) -> Result<(), StopReason> {
        let ops: Vec<_> = self.blocks.iter().map(|(r, n)| (&self.scratch, 0, r, 0, TOUCH.min(*n))).collect();
        self.dev.copy(&ops)
    }

    fn release_all(&mut self) -> Result<(), StopReason> {
        // No queda trabajo pendiente: toda copia se espera al enviarla.
        self.blocks.clear();
        self.blocks.shrink_to_fit();
        self.dev.alive()
    }

    fn held(&self) -> u64 {
        self.blocks.iter().map(|(_, n)| n).sum()
    }
}

/// Sin recursos: para el modo pasivo.
pub struct NoMemory;

impl GpuMemory for NoMemory {
    fn allocate(&mut self, _: u64) -> Result<(), StopReason> {
        Err(StopReason::AllocationFailed("este modo no reserva memoria".into()))
    }
    fn touch(&mut self) -> Result<(), StopReason> {
        Ok(())
    }
    fn release_all(&mut self) -> Result<(), StopReason> {
        Ok(())
    }
    fn held(&self) -> u64 {
        0
    }
}

/// Acceso temporal de la CPU a un búfer de subida o de lectura.
pub fn with_mapped<T>(r: &ID3D12Resource, bytes: u64, f: impl FnOnce(&mut [u8]) -> T) -> windows::core::Result<T> {
    let mut p: *mut c_void = std::ptr::null_mut();
    // SAFETY: el búfer tiene al menos `bytes` (lo garantiza quien llama, que lo creó) y sigue
    // asignado hasta `Unmap`.
    unsafe {
        r.Map(0, None, Some(&mut p))?;
        let out = f(std::slice::from_raw_parts_mut(p as *mut u8, bytes as usize));
        r.Unmap(0, None);
        Ok(out)
    }
}
