//! Textures that the processor fills by itself. From the first copy that a Mac's GPU makes, the
//! system keeps some 42 MB for it, however small that was. With one memory for both none is needed.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{MTLDevice, MTLOrigin, MTLPixelFormat, MTLRegion, MTLSize, MTLStorageMode, MTLTexture, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage};
use ori_render::gpu::Direct;
use ori_render::quad::Rect;
use ori_render::wgpu::{self, hal};
use std::ptr::NonNull;

struct Shared(Retained<ProtocolObject<dyn MTLDevice>>);

/// `None` where the GPU has a memory of its own.
pub fn direct(device: &wgpu::Device) -> Option<Box<dyn Direct>> {
    // SAFETY: it is only asked, and nothing of it is destroyed.
    let raw = unsafe { device.as_hal::<hal::api::Metal>() }?.raw_device().clone();
    raw.hasUnifiedMemory().then(|| Box::new(Shared(raw)) as Box<dyn Direct>)
}

impl Direct for Shared {
    fn texture(&self, device: &wgpu::Device, about: &wgpu::TextureDescriptor) -> Option<wgpu::Texture> {
        let format = match about.format {
            wgpu::TextureFormat::R8Unorm => MTLPixelFormat::R8Unorm,
            wgpu::TextureFormat::Rgba8Unorm => MTLPixelFormat::RGBA8Unorm,
            _ => return None,
        };
        let (width, height) = (about.size.width, about.size.height);
        // SAFETY: the sides are at least 1 and within what the GPU takes, as for any texture here.
        let wanted = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(format, width as usize, height as usize, false) };
        wanted.setStorageMode(MTLStorageMode::Shared);
        wanted.setUsage(MTLTextureUsage::ShaderRead);
        let raw = self.0.newTextureWithDescriptor(&wanted)?;
        let size = hal::CopyExtent { width, height, depth: 1 };
        // SAFETY: it is of this device and as described. What it holds counts as set, since all of
        // it is written before it is drawn with.
        Some(unsafe {
            let given = hal::metal::Device::texture_from_raw(raw, about.format, MTLTextureType::Type2D, 1, 1, size, None);
            device.create_texture_from_hal::<hal::api::Metal>(given, about, wgpu::wgt::TextureUses::RESOURCE, true)
        })
    }

    fn write(&self, texture: &wgpu::Texture, part: Rect, pixels: &[u8], stride: u32) {
        assert!(part.x >= 0 && part.y >= 0 && (part.x + part.width) as u32 <= texture.width() && (part.y + part.height) as u32 <= texture.height());
        let row = part.width as usize * texture.format().block_copy_size(None).unwrap_or(4) as usize;
        assert!(part.height > 0 && stride as usize >= row && pixels.len() >= stride as usize * (part.height as usize - 1) + row);
        let region = MTLRegion {
            origin: MTLOrigin { x: part.x as usize, y: part.y as usize, z: 0 },
            size: MTLSize { width: part.width as usize, height: part.height as usize, depth: 1 },
        };
        // SAFETY: the part lies within the texture, and there are pixels for all of it.
        unsafe {
            if let Some(held) = texture.as_hal::<hal::api::Metal>() {
                held.raw_handle().replaceRegion_mipmapLevel_withBytes_bytesPerRow(region, 0, NonNull::from(pixels).cast(), stride as usize);
            }
        }
    }
}
