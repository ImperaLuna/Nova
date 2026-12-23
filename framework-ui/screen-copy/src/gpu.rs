use crate::Problem;
use ash::{Device, Entry, Instance, ext, khr, vk};
use rustix::fs::{major, minor};
use std::ffi::CStr;
use std::os::fd::{FromRawFd, OwnedFd};
use std::rc::Rc;
use std::slice;

const SHRINK_STEP: u32 = 2;
const BYTES_PER_PIXEL: u32 = 4;
const PATIENCE_NANOS: u64 = 1_000_000_000;
const LOW_PRIORITY: [f32; 1] = [0.0];
const ONE_PLANE: u32 = 1;
const NEEDED: [&CStr; 4] = [
    khr::external_memory_fd::NAME,
    ext::external_memory_dma_buf::NAME,
    ext::image_drm_format_modifier::NAME,
    ext::queue_family_foreign::NAME,
];
const SHARED: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;
const WHOLE: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};
const LAYER: vk::ImageSubresourceLayers = vk::ImageSubresourceLayers {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    mip_level: 0,
    base_array_layer: 0,
    layer_count: 1,
};

fn refused(doing: &'static str) -> impl Fn(vk::Result) -> Problem {
    move |error| Problem::failed(doing, error)
}

struct Library {
    instance: Instance,
    _entry: Entry,
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: each Gpu destroys its device before it lets go of this, and nothing else comes from the instance.
        unsafe { self.instance.destroy_instance(None) };
    }
}

pub struct Gpu {
    device: Device,
    queue: vk::Queue,
    family: u32,
    pool: vk::CommandPool,
    card: vk::PhysicalDevice,
    library: Rc<Library>,
}

#[derive(Default)]
pub struct Graphics {
    library: Option<Rc<Library>>,
    gpu: Option<Gpu>,
}

impl Graphics {
    pub fn gpu(&mut self, compositors: Option<u64>) -> Result<&Gpu, Problem> {
        let gpu = match self.gpu.take() {
            Some(gpu) => gpu,
            None => self.open(compositors)?,
        };
        Ok(self.gpu.insert(gpu))
    }

    // NVIDIA's driver stops loading after about 20 Vulkan instances in a process, so one that has the card stays:
    // https://linear.app/imperaluna/issue/NOVA-265
    fn open(&mut self, compositors: Option<u64>) -> Result<Gpu, Problem> {
        let library = match &self.library {
            Some(library) => library.clone(),
            None => Rc::new(Library::load()?),
        };
        let card = library.card(compositors)?;
        self.library = Some(library.clone());
        Gpu::start(library, card)
    }

    pub fn close_device(&mut self) {
        self.gpu = None;
    }
}

pub struct Picture<'gpu> {
    gpu: &'gpu Gpu,
    image: vk::Image,
    held: vk::DeviceMemory,
    width: u32,
    height: u32,
}

pub struct SharedPicture<'gpu> {
    picture: Picture<'gpu>,
    pub memory: OwnedFd,
    pub modifier: u64,
    pub offset: u32,
    pub stride: u32,
}

impl Drop for Picture<'_> {
    fn drop(&mut self) {
        // SAFETY: shrink waited for the only work that uses them, and nothing else holds them.
        unsafe {
            self.gpu.device.destroy_image(self.image, None);
            self.gpu.device.free_memory(self.held, None);
        }
    }
}

struct Readback<'gpu> {
    gpu: &'gpu Gpu,
    buffer: vk::Buffer,
    held: vk::DeviceMemory,
}

impl Drop for Readback<'_> {
    fn drop(&mut self) {
        // SAFETY: as for Picture.
        unsafe {
            self.gpu.device.destroy_buffer(self.buffer, None);
            self.gpu.device.free_memory(self.held, None);
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: every picture borrows the Gpu, so none is left.
        unsafe {
            self.device.destroy_command_pool(self.pool, None);
            self.device.destroy_device(None);
        }
    }
}

impl Library {
    fn load() -> Result<Self, Problem> {
        // SAFETY: the Vulkan loader is safe to load, and Library keeps it for as long as the instance lives.
        let entry =
            unsafe { Entry::load() }.map_err(|error| Problem::Unsupported(format!("Vulkan isn't here: {error}")))?;
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_2);
        let info = vk::InstanceCreateInfo::default().application_info(&app);
        // SAFETY: info and what it points to outlive the call.
        let instance = unsafe { entry.create_instance(&info, None) }.map_err(refused("can't start Vulkan"))?;
        Ok(Self { instance, _entry: entry })
    }

    fn card(&self, compositors: Option<u64>) -> Result<vk::PhysicalDevice, Problem> {
        // SAFETY: the instance is alive.
        let cards = unsafe { self.instance.enumerate_physical_devices() }.map_err(refused("can't list the cards"))?;
        let mut cards = cards.into_iter();
        let found = match compositors {
            Some(device) => cards.find(|card| self.is_device(*card, device)),
            None => cards.next(),
        };
        let card = found.ok_or_else(|| Problem::Failed("the compositor's graphics card isn't there".into()))?;
        self.check_able(card)?;
        Ok(card)
    }

    fn check_able(&self, card: vk::PhysicalDevice) -> Result<(), Problem> {
        // SAFETY: the card came from this instance.
        let has = unsafe { self.instance.enumerate_device_extension_properties(card) }
            .map_err(refused("can't tell what the graphics card can do"))?;
        let lacks = |needed: &&CStr| !has.iter().any(|one| one.extension_name_as_c_str() == Ok(*needed));
        NEEDED.into_iter().find(|needed| lacks(needed)).map_or(Ok(()), |missing| {
            Err(Problem::Unsupported(format!("the graphics card has no {}", missing.to_string_lossy())))
        })
    }

    fn is_device(&self, card: vk::PhysicalDevice, device: u64) -> bool {
        let mut nodes = vk::PhysicalDeviceDrmPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut nodes);
        // SAFETY: the card came from this instance, and a driver without the extension leaves nodes as it is.
        unsafe { self.instance.get_physical_device_properties2(card, &mut properties) };
        let number = (i64::from(major(device)), i64::from(minor(device)));
        (nodes.has_primary != 0 && (nodes.primary_major, nodes.primary_minor) == number)
            || (nodes.has_render != 0 && (nodes.render_major, nodes.render_minor) == number)
    }
}

impl Gpu {
    fn start(library: Rc<Library>, card: vk::PhysicalDevice) -> Result<Self, Problem> {
        // SAFETY: the card came from this instance.
        let families = unsafe { library.instance.get_physical_device_queue_family_properties(card) };
        let family = families
            .iter()
            .position(|family| family.queue_flags.contains(vk::QueueFlags::GRAPHICS))
            .and_then(|family| u32::try_from(family).ok())
            .ok_or_else(|| Problem::Failed("the graphics card can't draw".into()))?;
        let queues = [vk::DeviceQueueCreateInfo::default().queue_family_index(family).queue_priorities(&LOW_PRIORITY)];
        let extensions = NEEDED.map(CStr::as_ptr);
        let info = vk::DeviceCreateInfo::default().queue_create_infos(&queues).enabled_extension_names(&extensions);
        // SAFETY: check_able found each extension on this card, and info outlives the call.
        let device = unsafe { library.instance.create_device(card, &info, None) }
            .map_err(refused("can't open the graphics card"))?;
        // SAFETY: the device was made with one queue of this family.
        let queue = unsafe { device.get_device_queue(family, 0) };
        let mut gpu = Self { device, queue, family, pool: vk::CommandPool::null(), card, library };
        let pool = vk::CommandPoolCreateInfo::default()
            .queue_family_index(family)
            .flags(vk::CommandPoolCreateFlags::TRANSIENT);
        // SAFETY: the family is the device's own.
        gpu.pool = unsafe { gpu.device.create_command_pool(&pool, None) }
            .map_err(refused("can't get room for the card's orders"))?;
        Ok(gpu)
    }

    pub fn modifiers(&self, format: vk::Format) -> Vec<u64> {
        let read = |list: &mut vk::DrmFormatModifierPropertiesListEXT| {
            let mut properties = vk::FormatProperties2::default().push_next(list);
            // SAFETY: the card came from this instance, and list has the room it says it has.
            unsafe { self.library.instance.get_physical_device_format_properties2(self.card, format, &mut properties) };
        };
        let mut counted = vk::DrmFormatModifierPropertiesListEXT::default();
        read(&mut counted);
        let mut found = vec![vk::DrmFormatModifierPropertiesEXT::default(); counted.drm_format_modifier_count as usize];
        read(&mut vk::DrmFormatModifierPropertiesListEXT::default().drm_format_modifier_properties(&mut found));
        let used = vk::FormatFeatureFlags::BLIT_SRC
            | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR
            | vk::FormatFeatureFlags::COLOR_ATTACHMENT;
        found
            .into_iter()
            .filter(|one| one.drm_format_modifier_plane_count == ONE_PLANE)
            .filter(|one| one.drm_format_modifier_tiling_features.contains(used))
            .map(|one| one.drm_format_modifier)
            .collect()
    }

    fn memory_type(&self, among: u32, wanted: vk::MemoryPropertyFlags) -> Result<u32, Problem> {
        // SAFETY: the card came from this instance.
        let has = unsafe { self.library.instance.get_physical_device_memory_properties(self.card) };
        has.memory_types_as_slice()
            .iter()
            .zip(0u32..)
            .find(|(kind, index)| among & (1 << index) != 0 && kind.property_flags.contains(wanted))
            .map(|(_, index)| index)
            .ok_or_else(|| Problem::Failed("the graphics card has no memory of the right kind".into()))
    }

    fn picture(&self, info: vk::ImageCreateInfo<'_>, shared: bool) -> Result<Picture<'_>, Problem> {
        let vk::Extent3D { width, height, .. } = info.extent;
        let info =
            info.image_type(vk::ImageType::TYPE_2D).mip_levels(1).array_layers(1).samples(vk::SampleCountFlags::TYPE_1);
        // SAFETY: info and what it points to outlive the call.
        let image = unsafe { self.device.create_image(&info, None) }.map_err(refused("can't make a picture"))?;
        let mut picture = Picture { gpu: self, image, held: vk::DeviceMemory::null(), width, height };
        // SAFETY: the image is this device's.
        let needs = unsafe { self.device.get_image_memory_requirements(image) };
        let mut only_for_it = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let mut leaves = vk::ExportMemoryAllocateInfo::default().handle_types(SHARED);
        let memory = vk::MemoryAllocateInfo::default()
            .allocation_size(needs.size)
            .memory_type_index(self.memory_type(needs.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)?)
            .push_next(&mut only_for_it);
        let memory = if shared { memory.push_next(&mut leaves) } else { memory };
        // SAFETY: the size and the kind are what the image asked for, and it takes the memory whole and once.
        unsafe {
            picture.held =
                self.device.allocate_memory(&memory, None).map_err(refused("no graphics memory for a picture"))?;
            self.device.bind_image_memory(image, picture.held, 0).map_err(refused("can't fill a picture"))?;
        }
        Ok(picture)
    }

    pub fn shared_picture(
        &self,
        format: vk::Format,
        width: u32,
        height: u32,
        modifiers: &[u64],
    ) -> Result<SharedPicture<'_>, Problem> {
        let mut layouts = vk::ImageDrmFormatModifierListCreateInfoEXT::default().drm_format_modifiers(modifiers);
        let mut leaves = vk::ExternalMemoryImageCreateInfo::default().handle_types(SHARED);
        let info = vk::ImageCreateInfo::default()
            .format(format)
            .extent(vk::Extent3D { width, height, depth: 1 })
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::COLOR_ATTACHMENT)
            .push_next(&mut layouts)
            .push_next(&mut leaves);
        let picture = self.picture(info, true)?;
        let handle = vk::MemoryGetFdInfoKHR::default().memory(picture.held).handle_type(SHARED);
        let files = khr::external_memory_fd::Device::new(&self.library.instance, &self.device);
        // SAFETY: the memory was made to be shared this way, and each call gives a file of its own.
        let memory = unsafe { files.get_memory_fd(&handle).map(|file| OwnedFd::from_raw_fd(file)) }
            .map_err(refused("can't share a picture"))?;
        let mut picked = vk::ImageDrmFormatModifierPropertiesEXT::default();
        let picks = ext::image_drm_format_modifier::Device::new(&self.library.instance, &self.device);
        let plane = vk::ImageSubresource::default().aspect_mask(vk::ImageAspectFlags::MEMORY_PLANE_0_EXT);
        // SAFETY: the image was made with one of modifiers, each of which has a plane 0.
        let layout = unsafe {
            picks
                .get_image_drm_format_modifier_properties(picture.image, &mut picked)
                .map_err(refused("can't tell a picture's layout"))?;
            self.device.get_image_subresource_layout(picture.image, plane)
        };
        let [offset, stride] = [layout.offset, layout.row_pitch].map(u32::try_from);
        let (Ok(offset), Ok(stride)) = (offset, stride) else {
            return Err(Problem::Failed("the screen is too large".into()));
        };
        Ok(SharedPicture { picture, memory, modifier: picked.drm_format_modifier, offset, stride })
    }

    fn small_picture(&self, width: u32, height: u32) -> Result<Picture<'_>, Problem> {
        let info = vk::ImageCreateInfo::default()
            .format(vk::Format::R8G8B8A8_UNORM)
            .extent(vk::Extent3D { width, height, depth: 1 })
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST);
        self.picture(info, false)
    }

    fn readback(&self, bytes: u64) -> Result<Readback<'_>, Problem> {
        let info = vk::BufferCreateInfo::default().size(bytes).usage(vk::BufferUsageFlags::TRANSFER_DST);
        // SAFETY: info outlives the call.
        let buffer = unsafe { self.device.create_buffer(&info, None) }.map_err(refused("can't make a buffer"))?;
        let mut readback = Readback { gpu: self, buffer, held: vk::DeviceMemory::null() };
        // SAFETY: the buffer is this device's.
        let needs = unsafe { self.device.get_buffer_memory_requirements(buffer) };
        let seen = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let memory = vk::MemoryAllocateInfo::default()
            .allocation_size(needs.size)
            .memory_type_index(self.memory_type(needs.memory_type_bits, seen)?);
        // SAFETY: the size and the kind are what the buffer asked for, and it takes the memory whole and once.
        unsafe {
            readback.held = self.device.allocate_memory(&memory, None).map_err(refused("no memory for a buffer"))?;
            self.device.bind_buffer_memory(buffer, readback.held, 0).map_err(refused("can't fill a buffer"))?;
        }
        Ok(readback)
    }

    pub fn shrink(&self, from: &SharedPicture<'_>, width: u32, height: u32) -> Result<Vec<u8>, Problem> {
        let sizes = steps((from.picture.width, from.picture.height), (width, height));
        let smaller: Vec<Picture<'_>> =
            sizes.into_iter().map(|(width, height)| self.small_picture(width, height)).collect::<Result<_, _>>()?;
        let bytes = u64::from(width * height * BYTES_PER_PIXEL);
        let readback = self.readback(bytes)?;
        self.run(|orders| self.order_shrink(orders, &from.picture, &smaller, readback.buffer))?;
        // SAFETY: the memory is visible, coherent and at least this long, and the card has finished with it.
        unsafe {
            let start = self
                .device
                .map_memory(readback.held, 0, bytes, vk::MemoryMapFlags::empty())
                .map_err(refused("can't read the small picture"))?;
            Ok(slice::from_raw_parts(start.cast::<u8>(), bytes as usize).to_vec())
        }
    }

    fn run(&self, order: impl FnOnce(vk::CommandBuffer)) -> Result<(), Problem> {
        let room = vk::CommandBufferAllocateInfo::default().command_pool(self.pool).command_buffer_count(1);
        // SAFETY: only this thread uses the pool, and follow leaves nothing running that uses the orders.
        unsafe {
            let orders =
                self.device.allocate_command_buffers(&room).map_err(refused("the graphics card takes no orders"))?;
            let followed = orders.first().map_or(Ok(()), |one| self.follow(*one, order));
            self.device.free_command_buffers(self.pool, &orders);
            followed.map_err(refused("the graphics card didn't shrink the screen"))
        }
    }

    fn follow(&self, orders: vk::CommandBuffer, order: impl FnOnce(vk::CommandBuffer)) -> Result<(), vk::Result> {
        let once = vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        let all = [orders];
        // SAFETY: the orders are fresh, only this thread uses the queue, and the fence goes once the queue is done.
        unsafe {
            self.device.begin_command_buffer(orders, &once)?;
            order(orders);
            self.device.end_command_buffer(orders)?;
            let done = self.device.create_fence(&vk::FenceCreateInfo::default(), None)?;
            let work = [vk::SubmitInfo::default().command_buffers(&all)];
            let ran = self
                .device
                .queue_submit(self.queue, &work, done)
                .and_then(|()| self.device.wait_for_fences(&[done], true, PATIENCE_NANOS))
                .or_else(|error| self.device.device_wait_idle().and(Err(error)));
            self.device.destroy_fence(done, None);
            ran
        }
    }

    fn order_shrink(&self, orders: vk::CommandBuffer, whole: &Picture<'_>, smaller: &[Picture<'_>], to: vk::Buffer) {
        let from_compositor = Turn {
            before: vk::ImageLayout::GENERAL,
            after: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            families: (vk::QUEUE_FAMILY_FOREIGN_EXT, self.family),
        };
        let to_fill = Turn {
            before: vk::ImageLayout::UNDEFINED,
            after: vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            families: (vk::QUEUE_FAMILY_IGNORED, vk::QUEUE_FAMILY_IGNORED),
        };
        let to_read = Turn {
            before: vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            after: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            ..to_fill
        };
        self.turn(orders, whole, from_compositor);
        let mut from = whole;
        for picture in smaller {
            self.turn(orders, picture, to_fill);
            let part = [vk::ImageBlit::default()
                .src_subresource(LAYER)
                .src_offsets([vk::Offset3D::default(), from.far_corner()])
                .dst_subresource(LAYER)
                .dst_offsets([vk::Offset3D::default(), picture.far_corner()])];
            // SAFETY: both pictures are the device's own, in the layouts named, and part stays inside them.
            unsafe {
                self.device.cmd_blit_image(
                    orders,
                    from.image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    picture.image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &part,
                    vk::Filter::LINEAR,
                );
            }
            self.turn(orders, picture, to_read);
            from = picture;
        }
        let part = [vk::BufferImageCopy::default().image_subresource(LAYER).image_extent(vk::Extent3D {
            width: from.width,
            height: from.height,
            depth: 1,
        })];
        let seen = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::HOST_READ)];
        // SAFETY: the buffer has room for the last picture, which is in the layout named.
        unsafe {
            self.device.cmd_copy_image_to_buffer(orders, from.image, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, to, &part);
            self.device.cmd_pipeline_barrier(
                orders,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &seen,
                &[],
                &[],
            );
        }
    }

    fn turn(&self, orders: vk::CommandBuffer, picture: &Picture<'_>, turn: Turn) {
        let barrier = [vk::ImageMemoryBarrier::default()
            .image(picture.image)
            .old_layout(turn.before)
            .new_layout(turn.after)
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE)
            .src_queue_family_index(turn.families.0)
            .dst_queue_family_index(turn.families.1)
            .subresource_range(WHOLE)];
        // SAFETY: the picture is the device's own.
        unsafe {
            self.device.cmd_pipeline_barrier(
                orders,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &barrier,
            );
        }
    }
}

#[derive(Clone, Copy)]
struct Turn {
    before: vk::ImageLayout,
    after: vk::ImageLayout,
    families: (u32, u32),
}

impl Picture<'_> {
    fn far_corner(&self) -> vk::Offset3D {
        vk::Offset3D { x: self.width.cast_signed(), y: self.height.cast_signed(), z: 1 }
    }
}

fn steps(from: (u32, u32), to: (u32, u32)) -> Vec<(u32, u32)> {
    let shrunk = |(width, height): &(u32, u32)| Some((width / SHRINK_STEP, height / SHRINK_STEP));
    std::iter::successors(shrunk(&from), shrunk)
        .take_while(|(width, height)| *width > to.0 && *height > to.1)
        .chain([to])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_shrinks_by_halves_so_no_pixel_is_skipped() {
        let halves = [(1920, 1080), (960, 540), (480, 270), (240, 135), (120, 67), (64, 36)];
        assert_eq!(steps((3840, 2160), (64, 36)), halves);
        assert_eq!(steps((1440, 2560), (64, 36)), [(720, 1280), (360, 640), (180, 320), (90, 160), (64, 36)]);
        assert_eq!(steps((100, 60), (64, 36)), [(64, 36)]);
    }
}
