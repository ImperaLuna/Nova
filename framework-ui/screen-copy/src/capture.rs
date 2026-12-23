use crate::Problem;
use crate::gpu::Gpu;
use crate::picture::{COLUMNS, ROWS, SmallCopy};
use crate::wayland::{Offer, Session};
use ash::vk;
use std::os::fd::AsFd;
use std::time::Duration;
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::Flags;

const PATIENCE: Duration = Duration::from_secs(1);
const WITHOUT_POINTER: i32 = 0;

pub fn copy(gpu: &mut Option<Gpu>, output: &str) -> Result<SmallCopy, Problem> {
    let mut session = Session::open(PATIENCE)?;
    let output = session.output(output)?;
    let frame = session.screens.capture_output(WITHOUT_POINTER, &output, &session.handle, ());
    session.wait_for(|told| told.offered)?;
    let offer = session
        .told
        .offer
        .ok_or_else(|| Problem::Unsupported("the compositor copies screens to shared memory only".into()))?;
    let gpu = match gpu {
        Some(gpu) => gpu,
        None => gpu.insert(Gpu::start(session.told.device)?),
    };
    let format = vulkan_format(offer)?;
    let modifiers: Vec<u64> = gpu
        .modifiers(format)
        .into_iter()
        .filter(|modifier| session.told.modifiers.contains(&(offer.format, *modifier)))
        .collect();
    if modifiers.is_empty() {
        return Err(Problem::Unsupported("the graphics card and the compositor share no picture layout".into()));
    }
    let shared = gpu.shared_picture(format, offer.width, offer.height, &modifiers)?;
    let params = session.memory.create_params(&session.handle, ());
    let [high, low] = [shared.modifier >> u32::BITS, shared.modifier & u64::from(u32::MAX)].map(|half| half as u32);
    params.add(shared.memory.as_fd(), 0, shared.offset, shared.stride, high, low);
    let size = [offer.width, offer.height].map(i32::try_from);
    let [Ok(width), Ok(height)] = size else {
        return Err(Problem::Failed("the screen is too large".into()));
    };
    let buffer = params.create_immed(width, height, offer.format, Flags::empty(), &session.handle, ());
    frame.copy(&buffer);
    session.wait_for(|told| told.ready)?;
    // Mesa leaves waiting for the compositor's drawing to whoever reads the memory, and a dma-buf turns readable once it is done:
    // https://docs.kernel.org/driver-api/dma-buf.html#implicit-fence-poll-support
    session.wait_drawn(shared.memory.as_fd())?;
    let bytes = gpu.shrink(&shared, COLUMNS as u32, ROWS as u32)?;
    SmallCopy::from_rgba(&bytes).ok_or_else(|| Problem::Failed("the small picture came back cut short".into()))
}

fn vulkan_format(offer: Offer) -> Result<vk::Format, Problem> {
    let code = offer.format.to_le_bytes();
    match &code {
        b"XR24" | b"AR24" => Ok(vk::Format::B8G8R8A8_UNORM),
        b"XB24" | b"AB24" => Ok(vk::Format::R8G8B8A8_UNORM),
        b"XR30" | b"AR30" => Ok(vk::Format::A2R10G10B10_UNORM_PACK32),
        b"XB30" | b"AB30" => Ok(vk::Format::A2B10G10R10_UNORM_PACK32),
        _ => Err(Problem::Unsupported(format!("the screen's pixel format {} is unknown", code.escape_ascii()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_and_ten_bit_screens_are_read_and_others_named() {
        let offer = |code: &[u8; 4]| Offer { format: u32::from_le_bytes(*code), width: 1, height: 1 };
        let read = |code| vulkan_format(offer(code)).map(vk::Format::as_raw);
        assert_eq!(read(b"AR24"), Ok(vk::Format::B8G8R8A8_UNORM.as_raw()));
        assert_eq!(read(b"XB30"), Ok(vk::Format::A2B10G10R10_UNORM_PACK32.as_raw()));
        let unknown = read(b"NV12");
        assert_eq!(unknown, Err(Problem::Unsupported("the screen's pixel format NV12 is unknown".into())));
    }
}
