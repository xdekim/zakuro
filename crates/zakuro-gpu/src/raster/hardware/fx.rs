//! frame generation w/ MetalFX's frame interpolation, on macOS thru MoltenVK, ZAKURO_METALFX=1 turns it on
//!
//! the draws frame interpolation matched go into the twins again where they are now, w/ where they were the frame b4,
//! and the twins' color holds how far each pixel moved instead of the picture in between (see motion.frag),
//! the draws that didn't move go into them still
//! a display transfer then turns that and the depth upright like the screen (see fx_gather.comp),
//! and MetalFX works the picture in between out of the screen's last two pictures w/ them,
//! on the Metal queue under the Vulkan one, into an image the presenter shows like the twins' upright picture

use std::collections::HashMap;
use std::ffi::c_void;

use ash::vk;

use super::{compile_pipeline, vk_error, Compute, Hardware, Image, Kind, Pass, PipelineKey, Recorded, VertexStage, FRAGMENT_CONSTANTS};

const MOTION_VERTEX_SPIRV: &[u8] = include_bytes!("../../../shaders/motion.vert.spv");
const MOTION_FRAGMENT_SPIRV: &[u8] = include_bytes!("../../../shaders/motion.frag.spv");
const GATHER_SPIRV: &[u8] = include_bytes!("../../../shaders/fx_gather.comp.spv");

/// the format the motion's upright, x and y in pixels, and the depth's
const MOTION_FORMAT: vk::Format = vk::Format::R16G16_SFLOAT;
const DEPTH_FORMAT: vk::Format = vk::Format::R32_SFLOAT;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn zakuro_fx_new(device: *mut c_void, width: u32, height: u32) -> *mut c_void;
    fn zakuro_fx_free(interpolator: *mut c_void);
    fn zakuro_fx_copy(queue: *mut c_void, from: *mut c_void, to: *mut c_void) -> i32;
    fn zakuro_fx_run(
        interpolator: *mut c_void,
        queue: *mut c_void,
        color: *mut c_void,
        previous: *mut c_void,
        depth: *mut c_void,
        motion: *mut c_void,
        output: *mut c_void,
        ui: *mut c_void,
        reset: i32,
        reversed: i32,
        aspect: f32,
        scale_x: f32,
        scale_y: f32,
    ) -> i32;
}

#[cfg(not(target_os = "macos"))]
unsafe fn zakuro_fx_new(_: *mut c_void, _: u32, _: u32) -> *mut c_void {
    std::ptr::null_mut()
}
#[cfg(not(target_os = "macos"))]
unsafe fn zakuro_fx_free(_: *mut c_void) {}
#[cfg(not(target_os = "macos"))]
unsafe fn zakuro_fx_copy(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> i32 {
    -1
}
#[cfg(not(target_os = "macos"))]
#[allow(clippy::too_many_arguments)]
unsafe fn zakuro_fx_run(_: *mut c_void, _: *mut c_void, _: *mut c_void, _: *mut c_void, _: *mut c_void, _: *mut c_void, _: *mut c_void, _: *mut c_void, _: i32, _: i32, _: f32, _: f32, _: f32) -> i32 {
    -1
}

/// the top screen's width, the rows of the buffers it's shown from
const TOP_SCREEN_WIDTH: u32 = 400;

/// the draws w/ a depth buffer into a buffer b4 one w/o is the HUD's, not the sky's, see is_ui
const WORLD_DRAWS: u32 = 8;

/// the blend function (GPUREG_BLEND_FUNC) the HUD takes motion away w/, what's there times one less the HUD's alpha
const UI_BLEND: u32 = 0x7070_0000;

/// does a blend function (GPUREG_BLEND_FUNC) leave none of what's behind, titles blend most of what's opaque
fn replaces(config: u32) -> bool {
    let equation = super::blend_equation(config);
    let keeps_none = equation.dst_color_blend_factor == vk::BlendFactor::ZERO;
    keeps_none && ![vk::BlendOp::MIN, vk::BlendOp::MAX].contains(&equation.color_blend_op)
}

/// does the GPU hand out the Metal objects under its Vulkan ones, which MetalFX needs
pub(super) fn metal_objects(instance: &ash::Instance, physical: vk::PhysicalDevice) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    // safe bc it's a query on a GPU of the instance
    let available = unsafe { instance.enumerate_device_extension_properties(physical) }.unwrap_or_default();
    available.iter().any(|e| e.extension_name_as_c_str() == Ok(ash::ext::metal_objects::NAME))
}

/// can frame generation be turned on, ZAKURO_METALFX=0 leaves it out
pub(super) fn wanted() -> bool {
    std::env::var("ZAKURO_METALFX").map_or(true, |value| value != "0")
}

pub(super) struct Fx {
    objects: ash::ext::metal_objects::Device,
    /// the MTLDevice and MTLCommandQueue under the Vulkan ones
    device: *mut c_void,
    queue: *mut c_void,
    vertex: vk::ShaderModule,
    fragment: vk::ShaderModule,
    /// the motion pass's pipelines, by whether they have a depth buffer, write motion and which channels
    pipelines: HashMap<(bool, bool, u32), vk::Pipeline>,
    gather: Option<Compute>,
    /// the depth buffer each color buffer was drawn w/ last, surfaces by index
    pairs: HashMap<usize, usize>,
    /// the draws w/ a depth buffer into each color buffer since its twin was made, the HUD comes after the world's
    depth_draws: HashMap<usize, u32>,
    /// each color buffer as it was b4 the HUD went over it, by surface, and the ones that have it this frame
    scenes: HashMap<usize, Image>,
    captured: std::collections::HashSet<usize>,
    /// MetalFX takes the HUD straight, not premultiplied, ZAKURO_METALFX_UI=straight
    straight: bool,
    /// depth only views of the depth buffers, for reading them, by surface and image
    depth_views: HashMap<(usize, u64), vk::ImageView>,
    /// each screen's buffer's, by surface
    /// by the buffer's size (see fx_key): a title shows a screen from two buffers in turn, and the pictures follow the screen
    screens: HashMap<usize, Screen>,
    /// the draw in between coming next carries where its vertices were, see raster::carry_previous
    moving: bool,
    /// depth runs from far to near, the 3DS has it run from near, ZAKURO_METALFX_DEPTH=reversed turns it around
    reversed: bool,
    /// on, see set_generating, ZAKURO_METALFX=1 turns it on from the start
    enabled: bool,
    /// ZAKURO_METALFX_SHOW=motion, depth, color or previous shows those in place of the picture in between
    /// (the last two are what MetalFX gets as this frame and the one b4), 0 for none
    show: i32,
    /// how long the last picture in between took, waiting for the GPU's frame and then MetalFX
    pub(super) timing: (std::time::Duration, std::time::Duration),
}

/// a screen's buffer's pictures and what MetalFX works from and into
struct Screen {
    size: (u32, u32),
    /// its last two pictures, the newest at latest
    colors: [Image; 2],
    latest: usize,
    motion: Image,
    depth: Image,
    output: Image,
    /// the HUD in the newest picture, alpha how much it covers
    ui: Image,
    /// colors, motion, depth, output and HUD as Metal has them
    textures: [*mut c_void; 6],
    interpolator: *mut c_void,
    /// display transfers into it, the one MetalFX last ran after, and the batches whose picture has motion and that it ran for
    displays: u64,
    ran_after: u64,
    gathered: Option<u64>,
    ran: Option<u64>,
}

impl Hardware {
    /// turns frame generation on when it's asked for and the device and system can do it
    pub(super) fn start_fx(&mut self, metal_objects: bool) {
        if !wanted() {
            return;
        }
        if !metal_objects {
            log::warn!("frame generation needs MetalFX, the GPU hands out no Metal objects");
            return;
        }
        match self.make_fx() {
            Ok(fx) => {
                log::info!("MetalFX frame generation available");
                self.fx = Some(Box::new(fx));
            }
            Err(error) => log::warn!("no frame generation, {error}"),
        }
    }

    fn make_fx(&mut self) -> Result<Fx, String> {
        let objects = ash::ext::metal_objects::Device::new(&self._shared.instance, &self.device);
        let mut device_info = vk::ExportMetalDeviceInfoEXT::default();
        let mut queue_info = vk::ExportMetalCommandQueueInfoEXT::default().queue(self.queue);
        let mut info = vk::ExportMetalObjectsInfoEXT::default().push_next(&mut device_info).push_next(&mut queue_info);
        // safe bc the structs chained live thru the call
        unsafe { (objects.fp().export_metal_objects_ext)(self.device.handle(), &mut info) };
        let (device, queue) = (device_info.mtl_device, queue_info.mtl_command_queue);
        if device.is_null() || queue.is_null() {
            return Err("MoltenVK gave no Metal device".into());
        }
        // a lil interpolator says whether the system and GPU have it
        // safe bc it's the MTLDevice MoltenVK handed out, the one made goes right away
        let probe = unsafe { zakuro_fx_new(device, 64, 64) };
        if probe.is_null() {
            return Err("MetalFX has no frame interpolation here".into());
        }
        // safe bc it was made just above
        unsafe { zakuro_fx_free(probe) };
        let module = |spirv: &[u8]| -> Result<vk::ShaderModule, String> {
            let words = ash::util::read_spv(&mut std::io::Cursor::new(spirv)).map_err(|e| e.to_string())?;
            // safe bc it's plain object creation on our device
            unsafe { self.device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None) }
                .map_err(vk_error("create a shader module"))
        };
        let (vertex, fragment) = (module(MOTION_VERTEX_SPIRV)?, module(MOTION_FRAGMENT_SPIRV)?);
        let reversed = std::env::var("ZAKURO_METALFX_DEPTH").is_ok_and(|value| value == "reversed");
        Ok(Fx {
            objects,
            device,
            queue,
            vertex,
            fragment,
            pipelines: HashMap::new(),
            gather: None,
            pairs: HashMap::new(),
            depth_draws: HashMap::new(),
            scenes: HashMap::new(),
            captured: Default::default(),
            straight: std::env::var("ZAKURO_METALFX_UI").is_ok_and(|value| value == "straight"),
            depth_views: HashMap::new(),
            screens: HashMap::new(),
            moving: false,
            enabled: std::env::var("ZAKURO_METALFX").is_ok_and(|value| value == "1"),
            reversed,
            timing: Default::default(),
            show: match std::env::var("ZAKURO_METALFX_SHOW").as_deref() {
                Ok("motion") => 1,
                Ok("depth") => 2,
                Ok("color") => 3,
                Ok("previous") => 4,
                _ => 0,
            },
        })
    }

    /// do draws into twins draw motion, frame generation on
    pub(crate) fn generates(&self) -> bool {
        self.fx.as_ref().is_some_and(|fx| fx.enabled)
    }

    /// how long the last picture in between waited for the GPU's frame, and took MetalFX
    pub(crate) fn generation_timing(&self) -> Option<(std::time::Duration, std::time::Duration)> {
        self.fx.as_ref().filter(|fx| fx.enabled).map(|fx| fx.timing)
    }

    /// turns frame generation on or off where it can be, w/ the twins off, whether it's on
    pub(crate) fn set_generating(&mut self, on: bool) -> bool {
        match self.fx.as_mut() {
            Some(fx) => {
                fx.enabled = on;
                for screen in fx.screens.values_mut() {
                    screen.gathered = None;
                    screen.ran_after = 0;
                }
                on
            }
            None => false,
        }
    }

    /// the next draw in between carries where its vertices were the frame b4
    pub(crate) fn set_moving(&mut self, moving: bool) {
        if let Some(fx) = self.fx.as_mut() {
            fx.moving = moving;
        }
    }

    /// does the draw being placed carry where its vertices were, see place, it's for that draw alone
    pub(super) fn take_moving(&mut self, pass: Pass) -> bool {
        self.fx.as_mut().is_some_and(|fx| std::mem::take(&mut fx.moving) && fx.enabled && pass == Pass::Twin)
    }

    /// what's left out of the color buffer drawn into, the depth buffer drawn w/ it
    pub(super) fn pair(&mut self, color: usize, depth: Option<usize>) {
        if let (Some(fx), Some(depth)) = (self.fx.as_mut(), depth) {
            fx.pairs.insert(color, depth);
            *fx.depth_draws.entry(color).or_default() += 1;
        }
    }

    /// is a draw the HUD's: blended w/o a depth buffer, after the world was drawn
    pub(super) fn is_ui(&self, color: usize, depth: bool, blend: Option<u32>) -> bool {
        let Some(fx) = self.fx.as_ref().filter(|fx| fx.enabled) else { return false };
        !depth && blend.is_some_and(|config| !replaces(config)) && fx.depth_draws.get(&color).is_some_and(|&draws| draws >= WORLD_DRAWS)
    }

    /// keeps the buffer as it is b4 the HUD's first draw over it this frame, the world alone for MetalFX
    pub(super) fn capture_scene(&mut self, color: usize) -> Result<(), String> {
        if self.fx.as_ref().is_none_or(|fx| fx.captured.contains(&color)) {
            return Ok(());
        }
        let (width, height) = (self.surfaces[color].width * self.scale, self.surfaces[color].height * self.scale);
        let made = self.fx.as_ref().and_then(|fx| fx.scenes.get(&color));
        if made.is_none() {
            let usage = vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::TRANSFER_DST;
            self.end_rendering();
            let image = self.image(width, height, super::COLOR_FORMAT, usage, vk::ImageAspectFlags::COLOR)?;
            if let Some(fx) = self.fx.as_mut() {
                fx.scenes.insert(color, image);
            }
        }
        let Some(scene) = self.fx.as_ref().and_then(|fx| fx.scenes.get(&color)).map(|scene| scene.image) else { return Ok(()) };
        self.end_rendering();
        self.barrier();
        let layers = vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
        let region = [vk::ImageCopy::default()
            .src_subresource(layers)
            .dst_subresource(layers)
            .extent(vk::Extent3D { width, height, depth: 1 })];
        // safe bc we're recording, outside rendering, between two images of the same size and format in the general layout
        unsafe {
            self.unfenced = true;
            self.device.cmd_copy_image(self.commands, self.surfaces[color].image.image, vk::ImageLayout::GENERAL, scene, vk::ImageLayout::GENERAL, &region);
        }
        self.uploads = true;
        if let Some(fx) = self.fx.as_mut() {
            fx.captured.insert(color);
        }
        Ok(())
    }

    /// a draw of the HUD's into twins, taking away the motion under what it covers as much as it covers it,
    /// thru its own fragment shader for its alpha
    pub(super) fn ui_draw(&mut self, recorded: Recorded, key: PipelineKey, translating: bool) -> Result<Option<Recorded>, String> {
        if recorded.color_mask == 0 || recorded.shaded.is_some() {
            return Ok(None);
        }
        let pipeline = match self.dynamic.blend {
            true => recorded.pipeline,
            false => self.pipeline_for(PipelineKey { blend: Some(UI_BLEND), logic_op: None, mask: 0xF, ..key }, translating)?,
        };
        Ok(Some(Recorded { pipeline, blend: Some(UI_BLEND), logic_op: None, color_mask: 0xF, ..recorded }))
    }

    /// a draw into twins as the motion pass draws it, none when it can't
    /// what blends or has a logic op leaves the motion of what's behind it, and what the GPU shades isn't drawn in it yet
    pub(super) fn motion_draw(&mut self, recorded: Recorded, moving: bool, placed: bool) -> Result<Option<Recorded>, String> {
        if !placed {
            return Ok(None);
        }
        let opaque = recorded.blend.is_none_or(replaces) && recorded.logic_op.is_none();
        let mask = if recorded.color_mask != 0 && opaque { 0xF } else { 0 };
        let pipeline = self.motion_pipeline(recorded.depth.is_some(), moving, mask)?;
        Ok(Some(Recorded { pipeline, blend: None, logic_op: None, color_mask: mask, ..recorded }))
    }

    fn motion_pipeline(&mut self, depth: bool, moving: bool, mask: u32) -> Result<vk::Pipeline, String> {
        // the mask's dynamic w/ the blend state
        let mask = if self.dynamic.blend { 0xF } else { mask };
        let Some(fx) = self.fx.as_mut() else { return Err("no frame generation".into()) };
        if let Some(&pipeline) = fx.pipelines.get(&(depth, moving, mask)) {
            return Ok(pipeline);
        }
        let mut fragment = [0u32; FRAGMENT_CONSTANTS];
        fragment[0] = moving as u32;
        let key = PipelineKey { blend: None, logic_op: None, mask, depth, vertex: VertexStage::Placed, fragment };
        let modules = [fx.vertex, fx.fragment];
        let pipeline = compile_pipeline(
            &self.device,
            self.pipeline_cache,
            self.layout,
            modules,
            &key,
            vk::PipelineCreateFlags::empty(),
            self.dynamic,
            self.depth_format,
        )?;
        if let Some(fx) = self.fx.as_mut() {
            fx.pipelines.insert((depth, moving, mask), pipeline);
        }
        Ok(pipeline)
    }

    /// a twin's color made, cleared to no motion instead of copying what the surface holds, true when it did
    pub(super) fn clear_twin(&mut self, index: usize) -> bool {
        if !self.generates() || !matches!(self.surfaces[index].kind, Kind::Color(_)) {
            return false;
        }
        if let Some(fx) = self.fx.as_mut() {
            fx.depth_draws.remove(&index);
            fx.captured.remove(&index);
        }
        let Some(twin) = &self.surfaces[index].twin else { return false };
        let range = [vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).level_count(1).layer_count(1)];
        // safe bc we're recording, outside rendering, into an image in the general layout made for transfers
        unsafe {
            self.unfenced = true;
            // no motion, no HUD, see motion.frag
            self.device.cmd_clear_color_image(
                self.commands,
                twin.image,
                vk::ImageLayout::GENERAL,
                &vk::ClearColorValue { float32: [128.0 / 255.0, 0.0, 0.0, 1.0] },
                &range,
            );
        }
        true
    }

    /// after a display transfer into target made its upright picture: that kept, and the motion and depth turned upright
    /// like it when the source has the motion pass's, constants as dispatch_transfer had them
    /// false when frame generation is off
    pub(super) fn fx_display(&mut self, source: usize, target: usize, constants: &[i32; 12]) -> Result<bool, String> {
        // the top screen's only, 400 wide (the buffer's rows), the bottom's 320: a game's touch screen hardly moves,
        // and a second MetalFX run each refresh in between left too little of it for the game
        if !self.generates() || !self.direct || self.surfaces[target].height < TOP_SCREEN_WIDTH {
            return Ok(false);
        }
        let Some(upright) = self.surfaces[target].upright.as_ref().map(|upright| upright.image.image) else {
            return Ok(true);
        };
        let size = (self.surfaces[target].height * self.scale, self.surfaces[target].width * self.scale);
        let key = self.fx_key(target);
        self.fx_screen(key, size)?;
        let batch = self.batch;
        let twinned = self.surfaces[source].twinned && self.twins;
        let Some(fx) = self.fx.as_mut() else { unreachable!("checked above") };
        let Some(screen) = fx.screens.get_mut(&key) else { unreachable!("made above") };
        screen.latest ^= 1;
        screen.displays += 1;
        screen.gathered = None;
        let kept = screen.colors[screen.latest].image;
        self.end_rendering();
        self.barrier();
        // the world alone, which the gather has, see fx_gather.comp
        if twinned {
            self.gather(source, target, size, constants)?;
            if let Some(screen) = self.fx.as_mut().and_then(|fx| fx.screens.get_mut(&key)) {
                screen.gathered = Some(batch);
            }
            return Ok(true);
        }
        let layers = vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
        let region = [vk::ImageCopy::default()
            .src_subresource(layers)
            .dst_subresource(layers)
            .extent(vk::Extent3D { width: size.0, height: size.1, depth: 1 })];
        // safe bc we're recording, outside rendering, between two images of the same size and format in the general layout
        unsafe {
            self.unfenced = true;
            self.device.cmd_copy_image(self.commands, upright, vk::ImageLayout::GENERAL, kept, vk::ImageLayout::GENERAL, &region);
        }
        Ok(true)
    }

    /// the screen a buffer shows, a title draws one into two buffers in turn, of the same size
    fn fx_key(&self, target: usize) -> usize {
        let surface = &self.surfaces[target];
        ((surface.width as usize) << 16) | surface.height as usize
    }

    /// the images for a screen, made the first time, or again at another size
    fn fx_screen(&mut self, target: usize, size: (u32, u32)) -> Result<(), String> {
        let Some(fx) = self.fx.as_mut() else { return Ok(()) };
        if fx.screens.get(&target).is_some_and(|screen| screen.size == size) {
            return Ok(());
        }
        if let Some(old) = fx.screens.remove(&target) {
            self.wait()?;
            self.drop_fx_screen(old);
        }
        let (width, height) = size;
        let color_usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::STORAGE;
        let storage = vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED;
        let output_usage = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::STORAGE;
        let aspect = vk::ImageAspectFlags::COLOR;
        let colors = [
            self.image_with(width, height, 1, super::COLOR_FORMAT, color_usage, aspect, true)?,
            self.image_with(width, height, 1, super::COLOR_FORMAT, color_usage, aspect, true)?,
        ];
        let motion = self.image_with(width, height, 1, MOTION_FORMAT, storage, aspect, true)?;
        let depth = self.image_with(width, height, 1, DEPTH_FORMAT, storage, aspect, true)?;
        let output = self.image_with(width, height, 1, super::COLOR_FORMAT, output_usage, aspect, true)?;
        let ui = self.image_with(width, height, 1, super::COLOR_FORMAT, storage, aspect, true)?;
        let images = [colors[0].image, colors[1].image, motion.image, depth.image, output.image, ui.image];
        let textures = images.map(|image| self.metal_texture(image));
        let Some(fx) = self.fx.as_ref() else { unreachable!("checked above") };
        // safe bc it's the MTLDevice MoltenVK handed out
        let interpolator = unsafe { zakuro_fx_new(fx.device, width, height) };
        let screen = Screen {
            size,
            colors,
            latest: 0,
            motion,
            depth,
            output,
            ui,
            textures,
            interpolator,
            displays: 0,
            ran_after: 0,
            gathered: None,
            ran: None,
        };
        if interpolator.is_null() || textures.iter().any(|texture| texture.is_null()) {
            self.drop_fx_screen(screen);
            return Err("MetalFX could not take the screen's pictures".into());
        }
        if let Some(fx) = self.fx.as_mut() {
            fx.screens.insert(target, screen);
        }
        Ok(())
    }

    /// the MTLTexture under an image made w/ image_with exporting it
    fn metal_texture(&self, image: vk::Image) -> *mut c_void {
        let Some(fx) = self.fx.as_ref() else { return std::ptr::null_mut() };
        let mut texture = vk::ExportMetalTextureInfoEXT::default().image(image).plane(vk::ImageAspectFlags::PLANE_0);
        let mut info = vk::ExportMetalObjectsInfoEXT::default().push_next(&mut texture);
        // safe bc the structs chained live thru the call, and the image is ours
        unsafe { (fx.objects.fp().export_metal_objects_ext)(self.device.handle(), &mut info) };
        texture.mtl_texture
    }

    /// the motion and depth upright, from the source's twin and the depth buffer it was drawn w/
    fn gather(&mut self, source: usize, target: usize, size: (u32, u32), constants: &[i32; 12]) -> Result<(), String> {
        let (layout, pipeline) = self.gather_pipeline()?;
        let sampler = self.sampler(super::Filtering::OFF)?;
        let depth = self.fx.as_ref().and_then(|fx| fx.pairs.get(&source).copied()).filter(|&depth| {
            let (s, d) = (&self.surfaces[source], &self.surfaces[depth]);
            d.width == s.width && d.height == s.height && matches!(d.kind, Kind::Depth(_))
        });
        let depth_view = match depth {
            Some(depth) => Some(self.depth_view(depth)?),
            None => None,
        };
        let motion_in = self.surface_view(source, true);
        let key = self.fx_key(target);
        let Some(screen) = self.fx.as_ref().and_then(|fx| fx.screens.get(&key)) else { return Ok(()) };
        let (motion_out, depth_out, shown_out, ui_out) = (screen.motion.view, screen.depth.view, screen.output.view, screen.ui.view);
        let scene_out = screen.colors[screen.latest].view;
        let final_in = self.surfaces[source].image.view;
        let fx = self.fx.as_ref().ok_or("no frame generation")?;
        let scene_in = match fx.captured.contains(&source) {
            true => fx.scenes.get(&source).map_or(final_in, |scene| scene.view),
            false => final_in,
        };
        let straight = fx.straight as i32;
        let show = self.fx.as_ref().map_or(0, |fx| fx.show);
        let infos = [
            [vk::DescriptorImageInfo::default().image_view(motion_in).image_layout(vk::ImageLayout::GENERAL)],
            [vk::DescriptorImageInfo::default()
                .sampler(sampler)
                .image_view(depth_view.unwrap_or(self.blank.view))
                .image_layout(vk::ImageLayout::GENERAL)],
            [vk::DescriptorImageInfo::default().image_view(motion_out).image_layout(vk::ImageLayout::GENERAL)],
            [vk::DescriptorImageInfo::default().image_view(depth_out).image_layout(vk::ImageLayout::GENERAL)],
            [vk::DescriptorImageInfo::default().image_view(shown_out).image_layout(vk::ImageLayout::GENERAL)],
            [vk::DescriptorImageInfo::default().image_view(scene_in).image_layout(vk::ImageLayout::GENERAL)],
            [vk::DescriptorImageInfo::default().image_view(ui_out).image_layout(vk::ImageLayout::GENERAL)],
            [vk::DescriptorImageInfo::default().image_view(final_in).image_layout(vk::ImageLayout::GENERAL)],
            [vk::DescriptorImageInfo::default().image_view(scene_out).image_layout(vk::ImageLayout::GENERAL)],
        ];
        let kinds = [
            vk::DescriptorType::STORAGE_IMAGE,
            vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
            vk::DescriptorType::STORAGE_IMAGE,
            vk::DescriptorType::STORAGE_IMAGE,
            vk::DescriptorType::STORAGE_IMAGE,
            vk::DescriptorType::STORAGE_IMAGE,
            vk::DescriptorType::STORAGE_IMAGE,
            vk::DescriptorType::STORAGE_IMAGE,
            vk::DescriptorType::STORAGE_IMAGE,
        ];
        let writes: Vec<_> = (0..9)
            .map(|binding| {
                vk::WriteDescriptorSet::default()
                    .dst_binding(binding as u32)
                    .descriptor_type(kinds[binding])
                    .image_info(&infos[binding])
            })
            .collect();
        let c = constants;
        let push: [i32; 12] = [size.0 as i32, size.1 as i32, c[3], c[2], c[4], c[5], c[6], c[9], c[10], depth_view.is_some() as i32, show, straight];
        let push: Vec<u8> = push.iter().flat_map(|c| c.to_le_bytes()).collect();
        self.end_rendering();
        self.barrier();
        // safe bc we're recording, outside rendering, w/ every image in the general layout
        unsafe {
            self.device.cmd_bind_pipeline(self.commands, vk::PipelineBindPoint::COMPUTE, pipeline);
            self.push.cmd_push_descriptor_set(self.commands, vk::PipelineBindPoint::COMPUTE, layout, 0, &writes);
            self.device.cmd_push_constants(self.commands, layout, vk::ShaderStageFlags::COMPUTE, 0, &push);
            self.unfenced = true;
            self.device.cmd_dispatch(self.commands, size.0.div_ceil(8), size.1.div_ceil(8), 1);
        }
        Ok(())
    }

    fn gather_pipeline(&mut self) -> Result<(vk::PipelineLayout, vk::Pipeline), String> {
        if self.fx.as_ref().is_some_and(|fx| fx.gather.is_none()) {
            let bindings = [
                vk::DescriptorType::STORAGE_IMAGE,
                vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                vk::DescriptorType::STORAGE_IMAGE,
                vk::DescriptorType::STORAGE_IMAGE,
                vk::DescriptorType::STORAGE_IMAGE,
                vk::DescriptorType::STORAGE_IMAGE,
                vk::DescriptorType::STORAGE_IMAGE,
                vk::DescriptorType::STORAGE_IMAGE,
                vk::DescriptorType::STORAGE_IMAGE,
            ];
            let gather = self.compute(GATHER_SPIRV, &bindings, 12 * 4)?;
            if let Some(fx) = self.fx.as_mut() {
                fx.gather = Some(gather);
            }
        }
        let gather = self.fx.as_ref().and_then(|fx| fx.gather.as_ref()).ok_or("no frame generation")?;
        Ok((gather.layout, gather.pipeline))
    }

    /// a view of a depth buffer's depth alone, for reading it
    fn depth_view(&mut self, index: usize) -> Result<vk::ImageView, String> {
        let image = self.surfaces[index].image.image;
        let key = (index, vk::Handle::as_raw(image));
        if let Some(&view) = self.fx.as_ref().and_then(|fx| fx.depth_views.get(&key)) {
            return Ok(view);
        }
        let range = vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::DEPTH).level_count(1).layer_count(1);
        // safe bc it's plain object creation on our device, of an image of ours
        let view = unsafe {
            self.device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(image)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(self.depth_format)
                    .subresource_range(range),
                None,
            )
        }
        .map_err(vk_error("create an image view"))?;
        if let Some(fx) = self.fx.as_mut() {
            fx.depth_views.insert(key, view);
        }
        Ok(view)
    }

    /// the picture in between a screen's last two, MetalFX's, run the first time it's asked for,
    /// none when frame generation is off (Some(None) when it has none for the screen)
    pub(super) fn fx_between(&mut self, index: usize, batch: u64) -> Result<Option<Option<(vk::Image, vk::ImageView)>>, String> {
        let index = self.fx_key(index);
        let Some(fx) = self.fx.as_ref().filter(|fx| fx.enabled) else { return Ok(None) };
        let Some(screen) = fx.screens.get(&index) else { return Ok(Some(None)) };
        if screen.gathered != Some(batch) || screen.displays < 2 {
            return Ok(Some(None));
        }
        let output = (screen.output.image, screen.output.view);
        if screen.ran == Some(batch) {
            return Ok(Some(Some(output)));
        }
        let show = fx.show;
        // the GPU's done w/ the pictures b4 Metal reads them
        let started = std::time::Instant::now();
        self.wait_for(batch)?;
        let waited = started.elapsed();
        if show == 1 || show == 2 {
            return Ok(Some(Some(output)));
        }
        let Some(fx) = self.fx.as_mut() else { unreachable!("checked above") };
        let Some(screen) = fx.screens.get_mut(&index) else { unreachable!("checked above") };
        let [first, second, motion, depth, output, ui] = screen.textures;
        let (color, previous) = if screen.latest == 0 { (first, second) } else { (second, first) };
        let reset = screen.ran_after + 1 != screen.displays;
        let aspect = screen.size.0 as f32 / screen.size.1 as f32;
        let scale = |name: &str| std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(1.0f32);
        let (scale_x, scale_y) = (scale("ZAKURO_METALFX_SX"), scale("ZAKURO_METALFX_SY"));
        if show >= 3 {
            let from = if show == 3 { color } else { previous };
            // safe bc the GPU's done w/ both, and the call waits for Metal
            unsafe { zakuro_fx_copy(fx.queue, from, output) };
            screen.ran = Some(batch);
            screen.ran_after = screen.displays;
            return Ok(Some(Some((screen.output.image, screen.output.view))));
        }
        // safe bc the textures are the images' under the screen, which the GPU's done w/, and the call waits for Metal
        let ran = unsafe {
            zakuro_fx_run(screen.interpolator, fx.queue, color, previous, depth, motion, output, ui, reset as i32, fx.reversed as i32, aspect, scale_x, scale_y)
        };
        if ran != 0 {
            return Err("MetalFX failed".into());
        }
        let timing = (waited, started.elapsed() - waited);
        if std::env::var_os("ZAKURO_METALFX_STATS").is_some() {
            eprintln!("fx timing wait {:.2} ms metal {:.2} ms", waited.as_secs_f64() * 1e3, (started.elapsed() - waited).as_secs_f64() * 1e3);
        }
        screen.ran = Some(batch);
        screen.ran_after = screen.displays;
        let made = (screen.output.image, screen.output.view);
        fx.timing = timing;
        Ok(Some(Some(made)))
    }

    fn drop_fx_screen(&self, screen: Screen) {
        // safe bc the caller waited for the GPU, and the interpolator is ours
        unsafe { zakuro_fx_free(screen.interpolator) };
        for image in screen.colors.iter().chain([&screen.motion, &screen.depth, &screen.output, &screen.ui]) {
            self.destroy_image(image);
        }
    }

    /// what frame generation made goes, the GPU's done
    pub(super) fn drop_fx(&mut self) {
        let Some(mut fx) = self.fx.take() else { return };
        for (_, screen) in fx.screens.drain() {
            self.drop_fx_screen(screen);
        }
        for (_, scene) in fx.scenes.drain() {
            self.destroy_image(&scene);
        }
        // safe bc the GPU's done w/ all of it
        unsafe {
            for (_, view) in fx.depth_views.drain() {
                self.device.destroy_image_view(view, None);
            }
            for (_, pipeline) in fx.pipelines.drain() {
                self.device.destroy_pipeline(pipeline, None);
            }
            if let Some(gather) = fx.gather.take() {
                self.device.destroy_pipeline(gather.pipeline, None);
                self.device.destroy_pipeline_layout(gather.layout, None);
                self.device.destroy_descriptor_set_layout(gather.set_layout, None);
                self.device.destroy_shader_module(gather.shader, None);
            }
            self.device.destroy_shader_module(fx.vertex, None);
            self.device.destroy_shader_module(fx.fragment, None);
        }
    }
}
