//! GPU 离屏帧渲染器（D3D11）。
//!
//! 从 E3/E4 的 GPU 精灵探针提取：把一份 `DrawList` 画到离屏 BGRA 纹理，再回读为预乘
//! RGBA。这里不创建窗口、不接 DirectComposition；调用方负责复用设备与 CPU 回退。
//!
//! ★ 当前 `examples/windui_dcomp_live_probe.rs` 仍保留独立实现；两条路径能画的
//! 命令集合和像素口径必须一起维护，后续应合并。

use std::cmp::Ordering;
use std::collections::HashMap;
use std::error::Error;
use std::ffi::c_void;
use std::io;
use std::rc::Rc;

use crate::core::color::Argb;
use crate::core::draw::{
    Blend as DrawBlend, BlendMode as DrawBlendMode, DrawCmd, DrawList, Paint as DrawPaint,
    Shape,
};
use crate::core::geometry::Rect as CoreRect;
use crate::core::image::RgbaBitmap;
use windui::geometry::{Color, Rect};
use windui::render::{DibTarget, RenderTarget};
use windui::spec::Align;
use windui::text::{DWriteEngine, TextEngine, TextStyle};
use windows::core::{Interface, PCSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob, ID3DInclude,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE,
    D3D11_BLEND_OP_ADD, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_ALWAYS,
    D3D11_CPU_ACCESS_READ, D3D11_CPU_ACCESS_WRITE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_FILL_SOLID, D3D11_FILTER, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_FILTER_MIN_MAG_MIP_POINT,
    D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_MAP_WRITE_DISCARD, D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_SAMPLER_DESC, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE,
    D3D11_USAGE_STAGING, D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilView,
    ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout, ID3D11PixelShader,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11Resource, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_R32G32_FLOAT,
    DXGI_SAMPLE_DESC,
};

pub type GpuResult<T> = Result<T, Box<dyn Error>>;

// 直播输出每帧只画桌宠+虚拟键盘；首帧约 631 个 quad（约 2,524 个顶点），
// 65,536 个顶点的动态缓冲会白占约 1.5 MiB。超限时 draw 会返回 Err，调用方按
// 既有 W6 路径回退 CPU，因此这里宁可用尽再调大，也不把内存常驻在空余容量上。
const MAX_SPRITE_VERTICES: usize = 16_384;
const TEXTURE_KEEP_FRAMES: u64 = 2;
/// 预滤波纹理按“源位图 + 目标整数尺寸”复用：走路/Jelly 的尺寸在若干整数像素间来回变化，
/// 只留两帧会每帧重新跑 Lanczos。保留约1秒@30fps，超过后自然淘汰，不保存任何源图副本。
/// 实测保留4秒会让动画尺寸变体堆到百余MiB提交内存；1秒已能覆盖一轮步态/形变整数尺寸复现。
const PRESCALED_TEXTURE_KEEP_FRAMES: u64 = 30;
const TEXT_FIT_PAD: f32 = 3.0;
const MIN_FIT_SCALE: f32 = 0.55;
const DIGIT_CAP_HEIGHT_EM: f32 = 0.72;
const LABEL_KEEP_FRAMES: u64 = 60;

const SPRITE_VS_SRC: &str = "struct VSOut { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; float4 color : COLOR0; };\n\
struct VSIn { float2 pos : POSITION; float2 uv : TEXCOORD0; float4 color : COLOR0; };\n\
VSOut main(VSIn i) {\n\
    VSOut o;\n\
    o.pos = float4(i.pos, 0.0, 1.0);\n\
    o.uv = i.uv;\n\
    o.color = i.color;\n\
    return o;\n\
}\n";

const SPRITE_PS_SRC: &str = "Texture2D Tex : register(t0);\n\
SamplerState Samp : register(s0);\n\
struct VSOut { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; float4 color : COLOR0; };\n\
float4 main(VSOut i) : SV_Target { return Tex.Sample(Samp, i.uv) * i.color; }\n";

const SPRITE_CIRCLE_PS_SRC: &str = "struct VSOut { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; float4 color : COLOR0; };\n\
float4 main(VSOut i) : SV_Target {\n\
    float2 p = i.uv * 2.0 - 1.0;\n\
    float d = length(p);\n\
    float w = max(fwidth(d), 1e-5);\n\
    float a = saturate((1.0 - d) / w + 0.5);\n\
    return i.color * a;\n\
}\n";

fn other_error(message: impl Into<String>) -> Box<dyn Error> {
    Box::new(io::Error::other(message.into()))
}

/// 列表里是否出现 `DrawCmd::Clear`。GPU 路径在绘制前已整帧清屏，不支持中途擦除；
/// 遇到必须显式报错交给 CPU 回退，静默跳过会留下本该被擦掉的像素。
fn draw_list_has_clear(list: &DrawList) -> bool {
    list.ordered().any(|cmd| matches!(cmd, DrawCmd::Clear(_)))
}

#[derive(Clone, Copy)]
pub struct GpuFrameView {
    dpi: f32,
    scale: f32,
    dx: f32,
    dy: f32,
}

impl GpuFrameView {
    /// 按裸参数构造视口：`dpi` 是文字引擎与最终坐标的物理换算倍率，`scale` 是世界坐标
    /// 到画布逻辑坐标的倍率，`origin` 是世界物理坐标原点（先乘 `scale` 再取负平移）。
    ///
    /// 浏览器源沿用旧 `render_into` 的 `(dpi = scale, scale = 1.0)`；窗口源的
    /// `(dpi = display_dpi, scale = 1.0 / world_dpi)` 让世界 → 逻辑 → 物理与 CPU
    /// `translate_offset` + windui Canvas 的换算同源。
    pub fn new(dpi: f32, scale: f32, origin: (f32, f32)) -> Self {
        Self {
            dpi,
            scale,
            dx: -origin.0 * scale,
            dy: -origin.1 * scale,
        }
    }

    fn x(&self, wx: f32) -> f32 {
        wx * self.scale + self.dx
    }

    fn y(&self, wy: f32) -> f32 {
        wy * self.scale + self.dy
    }

    fn len(&self, w: f32) -> f32 {
        w * self.scale
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SpriteVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TextureKey {
    ptr: usize,
    len: usize,
    w: u32,
    h: u32,
    /// 上传后纹理的实际尺寸：非 1:1 的像素画先 Lanczos 预缩到目标尺寸，再按纹理原尺寸区分缓存。
    dw: u32,
    dh: u32,
}

struct CachedTexture {
    _texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    _source: Rc<RgbaBitmap>,
    last_used: u64,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct LabelKey {
    text: String,
    size_bits: u32,
    rect_x_bits: u32,
    rect_y_bits: u32,
    rect_w_bits: u32,
    rect_h_bits: u32,
    color: u32,
    italic: bool,
    dpi_bits: u32,
    scale_bits: u32,
    dx_bits: u32,
    dy_bits: u32,
}

struct CachedLabel {
    _texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    dest_x: f32,
    dest_y: f32,
    width: u32,
    height: u32,
    last_used: u64,
}

/// 标签纹理的缓存键：内容 + 全部影响栅格化的输入（浮点按位比较，避免 NaN/±0 混淆）。
fn label_key(
    view: &GpuFrameView,
    rect: &CoreRect,
    text: &str,
    size: f32,
    color: Argb,
    italic: bool,
) -> LabelKey {
    LabelKey {
        text: text.to_owned(),
        size_bits: size.to_bits(),
        rect_x_bits: rect.x.to_bits(),
        rect_y_bits: rect.y.to_bits(),
        rect_w_bits: rect.w.to_bits(),
        rect_h_bits: rect.h.to_bits(),
        color: color.0,
        italic,
        dpi_bits: view.dpi.to_bits(),
        scale_bits: view.scale.to_bits(),
        dx_bits: view.dx.to_bits(),
        dy_bits: view.dy.to_bits(),
    }
}

/// 图像批能否走点采样：只有未旋转时才安全（旋转后最近邻会锯齿化）。
fn image_batch_point(nearest: bool, angle: f32) -> bool {
    nearest && angle.abs() < 1e-6
}

fn gpu_integer_upscale(ratio: f32) -> bool {
    if !(ratio > 0.0 && ratio < 1.0) {
        return false;
    }
    let n = 1.0 / ratio;
    (n - n.round()).abs() < 0.01 && n.round() >= 2.0
}

/// 与 `runtime::render::needs_prescale` 同一口径：整数倍最近邻放大保持硬边；缩小（UHD 皮肤
/// 到屏幕尺寸）与非整数倍放大的像素画先在 CPU Lanczos3 预滤波，再由 GPU 1:1 合成。
/// platform 层不能反向依赖 runtime，因此保留这条纯函数并在本文件单测锁住边界。
fn needs_gpu_prescale(bitmap: &RgbaBitmap, dw: u32, dh: u32) -> bool {
    let rw = bitmap.w as f32 / dw.max(1) as f32;
    let rh = bitmap.h as f32 / dh.max(1) as f32;
    if gpu_integer_upscale(rw) && gpu_integer_upscale(rh) {
        return false;
    }
    (rw - 1.0).abs() > 0.02 || (rh - 1.0).abs() > 0.02
}

/// 叠加全局 alpha 栈后的有效透明度。
fn combined_alpha(base: f32, alpha_now: f32) -> f32 {
    (base * alpha_now).clamp(0.0, 1.0)
}

struct LabelRaster {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    dest_x: f32,
    dest_y: f32,
}

struct DrawBatch {
    start: u32,
    count: u32,
    srv: ID3D11ShaderResourceView,
    point: bool,
    plus: bool,
    circle: bool,
}

pub struct SpriteRenderer {
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    circle_pixel_shader: ID3D11PixelShader,
    input_layout: ID3D11InputLayout,
    vertex_buffer: ID3D11Buffer,
    blend_state: ID3D11BlendState,
    plus_blend_state: ID3D11BlendState,
    point_sampler: ID3D11SamplerState,
    linear_sampler: ID3D11SamplerState,
    rasterizer: ID3D11RasterizerState,
    textures: HashMap<TextureKey, CachedTexture>,
    labels: HashMap<LabelKey, CachedLabel>,
    text_engine: DWriteEngine,
    _white_texture: ID3D11Texture2D,
    white_srv: ID3D11ShaderResourceView,
    frame_no: u64,
    total_images: u64,
    total_quads: u64,
}

impl SpriteRenderer {
    /// 供直接呈现到 DComp swapchain 的调用方复用；`vs_target`/`ps_target` 是着色器目标（如 `vs_5_0`/`ps_5_0`）。
    pub fn create_for_device(
        device: &ID3D11Device,
        vs_target: PCSTR,
        ps_target: PCSTR,
        dpi: f32,
    ) -> GpuResult<Self> {
        let vs_bytes = compile_shader(
            SPRITE_VS_SRC,
            PCSTR(c"SPRITE_VS_SRC".as_ptr().cast()),
            PCSTR(c"main".as_ptr().cast()),
            vs_target,
        )?;
        let ps_bytes = compile_shader(
            SPRITE_PS_SRC,
            PCSTR(c"SPRITE_PS_SRC".as_ptr().cast()),
            PCSTR(c"main".as_ptr().cast()),
            ps_target,
        )?;
        let circle_ps_bytes = compile_shader(
            SPRITE_CIRCLE_PS_SRC,
            PCSTR(c"SPRITE_CIRCLE_PS_SRC".as_ptr().cast()),
            PCSTR(c"main".as_ptr().cast()),
            ps_target,
        )?;
        Self::new(device, &vs_bytes, &ps_bytes, &circle_ps_bytes, dpi)
    }

    fn new(
        device: &ID3D11Device,
        vs_bytes: &[u8],
        ps_bytes: &[u8],
        circle_ps_bytes: &[u8],
        dpi: f32,
    ) -> GpuResult<Self> {
        let mut vertex_shader = None;
        // SAFETY: device 存活，字节码在函数内有效；创建出的接口由返回结构体持有。
        unsafe {
            device.CreateVertexShader(vs_bytes, None, Some(&mut vertex_shader))?;
        }
        let vertex_shader =
            vertex_shader.ok_or_else(|| other_error("CreateVertexShader 未返回着色器"))?;
        let mut pixel_shader = None;
        // SAFETY: 同上。
        unsafe {
            device.CreatePixelShader(ps_bytes, None, Some(&mut pixel_shader))?;
        }
        let pixel_shader =
            pixel_shader.ok_or_else(|| other_error("CreatePixelShader 未返回着色器"))?;
        let mut circle_pixel_shader = None;
        // SAFETY: 同上；圆形的像素着色器也由返回结构体持有。
        unsafe {
            device.CreatePixelShader(circle_ps_bytes, None, Some(&mut circle_pixel_shader))?;
        }
        let circle_pixel_shader = circle_pixel_shader
            .ok_or_else(|| other_error("CreatePixelShader 未返回圆形着色器"))?;

        let input_elements = [
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(c"POSITION".as_ptr().cast()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(c"TEXCOORD".as_ptr().cast()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 8,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(c"COLOR".as_ptr().cast()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 16,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        ];
        let mut input_layout = None;
        // SAFETY: 元素数组与顶点着色器字节码在调用期间有效。
        unsafe {
            device.CreateInputLayout(
                &input_elements,
                vs_bytes,
                Some(&mut input_layout),
            )?;
        }
        let input_layout =
            input_layout.ok_or_else(|| other_error("CreateInputLayout 未返回布局"))?;

        let vertex_stride = std::mem::size_of::<SpriteVertex>() as u32;
        let buffer_desc = D3D11_BUFFER_DESC {
            ByteWidth: MAX_SPRITE_VERTICES as u32 * vertex_stride,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut vertex_buffer = None;
        // SAFETY: 动态顶点缓冲无需初始数据。
        unsafe {
            device.CreateBuffer(&buffer_desc, None, Some(&mut vertex_buffer))?;
        }
        let vertex_buffer =
            vertex_buffer.ok_or_else(|| other_error("CreateBuffer 未返回顶点缓冲"))?;

        let blend_target = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let blend_desc = D3D11_BLEND_DESC {
            AlphaToCoverageEnable: false.into(),
            IndependentBlendEnable: false.into(),
            RenderTarget: [blend_target; 8],
        };
        let mut blend_state = None;
        // SAFETY: 合成本身只读结构；接口由返回结构体持有。
        unsafe {
            device.CreateBlendState(&blend_desc, Some(&mut blend_state))?;
        }
        let blend_state =
            blend_state.ok_or_else(|| other_error("CreateBlendState 未返回混合状态"))?;

        let plus_target = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_ONE,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_ONE,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let plus_desc = D3D11_BLEND_DESC {
            AlphaToCoverageEnable: false.into(),
            IndependentBlendEnable: false.into(),
            RenderTarget: [plus_target; 8],
        };
        let mut plus_blend_state = None;
        // SAFETY: 合成本身只读结构；接口由返回结构体持有。
        unsafe {
            device.CreateBlendState(&plus_desc, Some(&mut plus_blend_state))?;
        }
        let plus_blend_state = plus_blend_state
            .ok_or_else(|| other_error("CreateBlendState 未返回加色混合状态"))?;

        let point_sampler =
            create_sampler(device, D3D11_FILTER_MIN_MAG_MIP_POINT)?;
        let linear_sampler =
            create_sampler(device, D3D11_FILTER_MIN_MAG_MIP_LINEAR)?;

        let rasterizer_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: windows::Win32::Graphics::Direct3D11::D3D11_CULL_NONE,
            FrontCounterClockwise: false.into(),
            DepthBias: 0,
            DepthBiasClamp: 0.0,
            SlopeScaledDepthBias: 0.0,
            DepthClipEnable: true.into(),
            ScissorEnable: false.into(),
            MultisampleEnable: false.into(),
            AntialiasedLineEnable: false.into(),
        };
        let mut rasterizer = None;
        // SAFETY: 光栅化状态只读结构；接口持有于结构体。
        unsafe {
            device.CreateRasterizerState(&rasterizer_desc, Some(&mut rasterizer))?;
        }
        let rasterizer =
            rasterizer.ok_or_else(|| other_error("CreateRasterizerState 未返回状态"))?;

        let mut text_engine = DWriteEngine::new();
        text_engine.set_scale(dpi);
        let (white_texture, white_srv) =
            create_texture_srv(device, 1, 1, &[255, 255, 255, 255])?;

        Ok(Self {
            vertex_shader,
            pixel_shader,
            circle_pixel_shader,
            input_layout,
            vertex_buffer,
            blend_state,
            plus_blend_state,
            point_sampler,
            linear_sampler,
            rasterizer,
            textures: HashMap::new(),
            labels: HashMap::new(),
            text_engine,
            _white_texture: white_texture,
            white_srv,
            frame_no: 0,
            total_images: 0,
            total_quads: 0,
        })
    }

    pub fn configure(&self, context: &ID3D11DeviceContext, width: u32, height: u32) {
        // SAFETY: 所有状态接口都由本结构体持有且存活；viewport 数组在调用期间有效。
        unsafe {
            context.VSSetShader(&self.vertex_shader, None);
            context.PSSetShader(&self.pixel_shader, None);
            context.IASetInputLayout(&self.input_layout);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.OMSetBlendState(&self.blend_state, Some(&[0.0; 4]), u32::MAX);
            context.RSSetState(&self.rasterizer);
            let viewport = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: width as f32,
                Height: height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            context.RSSetViewports(Some(&[viewport]));
        }
    }

    fn texture_srv(
        &mut self,
        device: &ID3D11Device,
        bitmap: &Rc<RgbaBitmap>,
        frame_no: u64,
        prescaled: Option<(u32, u32)>,
    ) -> GpuResult<ID3D11ShaderResourceView> {
        let (dw, dh) = prescaled.unwrap_or((bitmap.w, bitmap.h));
        let key = TextureKey {
            ptr: Rc::as_ptr(bitmap) as usize,
            len: bitmap.rgba.len(),
            w: bitmap.w,
            h: bitmap.h,
            dw,
            dh,
        };
        if let Some(entry) = self.textures.get_mut(&key) {
            entry.last_used = frame_no;
            return Ok(entry.srv.clone());
        }
        let expected = (bitmap.w as usize)
            .checked_mul(bitmap.h as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| other_error("位图尺寸过大，无法创建 GPU 纹理"))?;
        if bitmap.rgba.len() < expected {
            return Err(other_error(format!(
                "位图缓冲过短：{} < {}",
                bitmap.rgba.len(),
                expected
            )));
        }
        // 与原 CPU 光栅的像素画预滤波同口径：非 1:1 的目标先 Lanczos3 缩到设备像素再上传，
        // 避免 D3D 点采样/2×2 双线性在缩小 UHD 脚图时跳过纹素、把曲线描边打成阶梯。
        let resampled = if (dw, dh) != (bitmap.w, bitmap.h) {
            Some(
                crate::core::image::resample(bitmap, dw, dh)
                    .ok_or_else(|| other_error(format!("高质量预缩放失败：{}×{} → {dw}×{dh}", bitmap.w, bitmap.h)))?,
            )
        } else {
            None
        };
        let upload: &RgbaBitmap = match &resampled {
            Some(bitmap) => bitmap,
            None => bitmap,
        };
        let pixels = premultiply_bgra(upload);
        let (texture, srv) = create_texture_srv(device, upload.w, upload.h, &pixels)?;
        let entry = CachedTexture {
            _texture: texture,
            srv: srv.clone(),
            _source: Rc::clone(bitmap),
            last_used: frame_no,
        };
        self.textures.insert(key, entry);
        Ok(srv)
    }

    #[allow(clippy::too_many_arguments)]
    fn label_srv(
        &mut self,
        device: &ID3D11Device,
        view: &GpuFrameView,
        rect: &CoreRect,
        text: &str,
        size: f32,
        color: Argb,
        italic: bool,
        frame_no: u64,
    ) -> GpuResult<(ID3D11ShaderResourceView, f32, f32, u32, u32)> {
        let key = label_key(view, rect, text, size, color, italic);
        if let Some(entry) = self.labels.get_mut(&key) {
            entry.last_used = frame_no;
            return Ok((
                entry.srv.clone(),
                entry.dest_x,
                entry.dest_y,
                entry.width,
                entry.height,
            ));
        }
        let raster =
            rasterize_label(&mut self.text_engine, view, rect, text, size, color, italic)?;
        let (texture, srv) =
            create_texture_srv(device, raster.width, raster.height, &raster.pixels)?;
        self.labels.insert(
            key,
            CachedLabel {
                _texture: texture,
                srv: srv.clone(),
                dest_x: raster.dest_x,
                dest_y: raster.dest_y,
                width: raster.width,
                height: raster.height,
                last_used: frame_no,
            },
        );
        Ok((srv, raster.dest_x, raster.dest_y, raster.width, raster.height))
    }

    fn evict_caches(&mut self, frame_no: u64) {
        self.textures
            .retain(|key, entry| {
                let keep = if (key.dw, key.dh) != (key.w, key.h) {
                    PRESCALED_TEXTURE_KEEP_FRAMES
                } else {
                    TEXTURE_KEEP_FRAMES
                };
                frame_no.saturating_sub(entry.last_used) <= keep
            });
        self.labels
            .retain(|_, entry| frame_no.saturating_sub(entry.last_used) <= LABEL_KEEP_FRAMES);
    }

    pub fn draw(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        draw_list: &DrawList,
        view: &GpuFrameView,
        window_w: u32,
        window_h: u32,
    ) -> GpuResult<(u32, u32)> {
        let frame_no = self.frame_no;
        let mut vertices = Vec::<SpriteVertex>::new();
        let mut batches = Vec::<DrawBatch>::new();
        let mut alpha_stack = Vec::<f32>::new();
        let mut alpha_now = 1.0_f32;
        let mut image_count = 0_u64;
        let images = draw_list.images();
        let white_srv = self.white_srv.clone();
        let dpi = view.dpi;
        let window_w_f = window_w as f32;
        let window_h_f = window_h as f32;
        for cmd in draw_list.ordered() {
            match cmd {
                DrawCmd::PushAlpha(a) => {
                    alpha_now *= a.clamp(0.0, 1.0);
                    alpha_stack.push(alpha_now);
                }
                DrawCmd::PopAlpha => {
                    alpha_stack.pop();
                    alpha_now = alpha_stack.last().copied().unwrap_or(1.0);
                }
                DrawCmd::Clear(_) => {
                    return Err(other_error("GPU sprite 不支持 DrawCmd::Clear，回退 CPU"));
                }
                DrawCmd::Image {
                    idx,
                    dest,
                    alpha,
                    nearest,
                    angle,
                } => {
                    let Some(bitmap) = images.get(*idx) else {
                        continue;
                    };
                    let x = view.x(dest.x).round() as i32;
                    let y = view.y(dest.y).round() as i32;
                    let w = view.len(dest.w).max(1.0).round() as i32;
                    let h = view.len(dest.h).max(1.0).round() as i32;
                    let x_px = x as f32 * view.dpi;
                    let y_px = y as f32 * view.dpi;
                    let w_px = w as f32 * view.dpi;
                    let h_px = h as f32 * view.dpi;
                    let target = (w_px.max(1.0).round() as u32, h_px.max(1.0).round() as u32);
                    // 最近邻图的旋转也先预缩放（与 CPU 路径一致）；普通平滑图只在轴对齐时预滤波，
                    // 已旋转的平滑图保留原纹理交给双线性旋转采样，避免先缩小损失边缘。
                    let aligned = angle.abs() < 1e-6;
                    let prescaled = ((*nearest || aligned) && needs_gpu_prescale(bitmap, target.0, target.1))
                        .then_some(target);
                    let srv = self.texture_srv(device, bitmap, frame_no, prescaled)?;
                    let point = image_batch_point(*nearest, *angle);
                    ensure_quad_room(&vertices)?;
                    let start = u32::try_from(vertices.len())
                        .map_err(|_| other_error("顶点数量溢出"))?;
                    let a = combined_alpha(*alpha, alpha_now);
                    push_sprite_quad(
                        &mut vertices,
                        x_px,
                        y_px,
                        w_px,
                        h_px,
                        *angle,
                        [a, a, a, a],
                        window_w_f,
                        window_h_f,
                    );
                    push_batch(&mut batches, start, 6, &srv, point, false, false);
                    image_count += 1;
                }
                DrawCmd::Fill {
                    shape,
                    paint,
                    alpha,
                    blend,
                } => {
                    let plus = blend_is_plus(*blend)?;
                    let color = solid_paint(paint)?;
                    let qcolor =
                        premultiply_color(color, combined_alpha(*alpha, alpha_now));
                    match shape {
                        Shape::Rect { rect, radius } => {
                            if *radius > 0.0 {
                                return Err(other_error("GPU 渲染暂不支持圆角矩形 Fill"));
                            }
                            emit_solid_quad(
                                &mut vertices,
                                &mut batches,
                                &white_srv,
                                view.x(rect.x),
                                view.y(rect.y),
                                view.len(rect.w),
                                view.len(rect.h),
                                qcolor,
                                plus,
                                dpi,
                                window_w_f,
                                window_h_f,
                            )?;
                        }
                        Shape::Circle { center, radius } => {
                            emit_fill_circle(
                                &mut vertices,
                                &mut batches,
                                &white_srv,
                                view.x(center.x),
                                view.y(center.y),
                                view.len(*radius),
                                qcolor,
                                plus,
                                dpi,
                                window_w_f,
                                window_h_f,
                            )?;
                        }
                        Shape::Polyline { points, closed } => {
                            if !*closed {
                                return Err(other_error(
                                    "GPU 渲染只支持闭合 Polyline 的 Fill",
                                ));
                            }
                            let mapped: Vec<(f32, f32)> = draw_list
                                .range(*points)
                                .iter()
                                .map(|p| (view.x(p.x), view.y(p.y)))
                                .collect();
                            emit_fill_polygon(
                                &mut vertices,
                                &mut batches,
                                &white_srv,
                                &mapped,
                                qcolor,
                                plus,
                                dpi,
                                window_w_f,
                                window_h_f,
                            )?;
                        }
                        _ => {
                            return Err(other_error(
                                "GPU 渲染暂不支持 Ellipse/Line 的 Fill",
                            ));
                        }
                    }
                }
                DrawCmd::Stroke {
                    shape,
                    paint,
                    alpha,
                    width,
                    blend,
                    ..
                } => {
                    let Shape::Rect { rect, radius } = shape else {
                        return Err(other_error(
                            "E3.3 GPU 渲染暂不支持非矩形 Stroke",
                        ));
                    };
                    if *radius > 0.0 {
                        return Err(other_error("E3.3 GPU 渲染暂不支持圆角矩形 Stroke"));
                    }
                    let plus = blend_is_plus(*blend)?;
                    let stroke_width = view.len(*width);
                    if stroke_width <= 0.0 {
                        continue;
                    }
                    let color = solid_paint(paint)?;
                    let qcolor =
                        premultiply_color(color, combined_alpha(*alpha, alpha_now));
                    let x = view.x(rect.x);
                    let y = view.y(rect.y);
                    let w = view.len(rect.w);
                    let h = view.len(rect.h);
                    let hw = stroke_width * 0.5;
                    emit_solid_quad(
                        &mut vertices,
                        &mut batches,
                        &white_srv,
                        x - hw,
                        y - hw,
                        w + 2.0 * hw,
                        2.0 * hw,
                        qcolor,
                        plus,
                        dpi,
                        window_w_f,
                        window_h_f,
                    )?;
                    emit_solid_quad(
                        &mut vertices,
                        &mut batches,
                        &white_srv,
                        x - hw,
                        y + h - hw,
                        w + 2.0 * hw,
                        2.0 * hw,
                        qcolor,
                        plus,
                        dpi,
                        window_w_f,
                        window_h_f,
                    )?;
                    if h > 2.0 * hw {
                        emit_solid_quad(
                            &mut vertices,
                            &mut batches,
                            &white_srv,
                            x - hw,
                            y + hw,
                            2.0 * hw,
                            h - 2.0 * hw,
                            qcolor,
                            plus,
                            dpi,
                            window_w_f,
                            window_h_f,
                        )?;
                        emit_solid_quad(
                            &mut vertices,
                            &mut batches,
                            &white_srv,
                            x + w - hw,
                            y + hw,
                            2.0 * hw,
                            h - 2.0 * hw,
                            qcolor,
                            plus,
                            dpi,
                            window_w_f,
                            window_h_f,
                        )?;
                    }
                }
                DrawCmd::TextInBox {
                    rect,
                    text,
                    size,
                    color,
                    alpha,
                    italic,
                } => {
                    if text.is_empty() || *size <= 0.0 {
                        continue;
                    }
                    ensure_quad_room(&vertices)?;
                    let (srv, dest_x, dest_y, tex_w, tex_h) = self.label_srv(
                        device, view, rect, text, *size, *color, *italic, frame_no,
                    )?;
                    let a = combined_alpha((*alpha).unwrap_or(1.0), alpha_now);
                    let start = u32::try_from(vertices.len())
                        .map_err(|_| other_error("顶点数量溢出"))?;
                    push_sprite_quad(
                        &mut vertices,
                        dest_x,
                        dest_y,
                        tex_w as f32,
                        tex_h as f32,
                        0.0,
                        [a, a, a, a],
                        window_w_f,
                        window_h_f,
                    );
                    push_batch(&mut batches, start, 6, &srv, true, false, false);
                }
                DrawCmd::Text { .. } | DrawCmd::TextCentered { .. } => {
                    return Err(other_error(format!(
                        "E3.3 GPU 渲染暂不支持 DrawCmd::{}",
                        command_name(cmd)
                    )));
                }
            }
        }

        let batch_count = u32::try_from(batches.len()).map_err(|_| other_error("批次数溢出"))?;
        let quad_count =
            u32::try_from(vertices.len() / 6).map_err(|_| other_error("四边形数溢出"))?;
        if !batches.is_empty() {
            let byte_len = vertices
                .len()
                .checked_mul(std::mem::size_of::<SpriteVertex>())
                .ok_or_else(|| other_error("顶点字节数溢出"))?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: vertex_buffer 由同一设备创建并存活；Map 成功后复制 vertices 的字节，
            // 每个返回路径都会 Unmap。
            unsafe {
                context.Map(
                    &self.vertex_buffer,
                    0,
                    D3D11_MAP_WRITE_DISCARD,
                    0,
                    Some(&mut mapped),
                )?;
                if mapped.pData.is_null() {
                    context.Unmap(&self.vertex_buffer, 0);
                    return Err(other_error("映射顶点缓冲失败：pData 为空"));
                }
                // SAFETY: pData 是本次 `Map(WRITE_DISCARD)` 返回的映射区，容量不小于
                // vertex_buffer 的字节数（≥ byte_len = len * size_of::<SpriteVertex>()）；
                // 源是独立的 `vertices: Vec`，与目标映射区不重叠，且 Unmap 前复制完成。
                std::ptr::copy_nonoverlapping(
                    vertices.as_ptr().cast::<u8>(),
                    mapped.pData.cast::<u8>(),
                    byte_len,
                );
                context.Unmap(&self.vertex_buffer, 0);
            }

            let buffers = [Some(self.vertex_buffer.clone())];
            let strides = [std::mem::size_of::<SpriteVertex>() as u32];
            let offsets = [0u32];
            // SAFETY: 数组在调用期间有效；缓冲由本结构体持有且与设备匹配。
            unsafe {
                context.IASetVertexBuffers(
                    0,
                    1,
                    Some(buffers.as_ptr()),
                    Some(strides.as_ptr()),
                    Some(offsets.as_ptr()),
                );
                for batch in &batches {
                    let pixel_shader = if batch.circle {
                        &self.circle_pixel_shader
                    } else {
                        &self.pixel_shader
                    };
                    context.PSSetShader(pixel_shader, None);
                    let blend_state = if batch.plus {
                        &self.plus_blend_state
                    } else {
                        &self.blend_state
                    };
                    context.OMSetBlendState(blend_state, Some(&[0.0; 4]), u32::MAX);
                    let sampler = if batch.point {
                        &self.point_sampler
                    } else {
                        &self.linear_sampler
                    };
                    context.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
                    context.PSSetShaderResources(0, Some(&[Some(batch.srv.clone())]));
                    context.Draw(batch.count, batch.start);
                }
                let null_views: [Option<ID3D11ShaderResourceView>; 1] = [None];
                context.PSSetShaderResources(0, Some(&null_views));
            }
        }

        self.total_images = self.total_images.saturating_add(image_count);
        self.total_quads = self.total_quads.saturating_add(quad_count as u64);
        self.frame_no = frame_no.saturating_add(1);
        self.evict_caches(frame_no);
        Ok((batch_count, quad_count))
    }
}

fn create_sampler(
    device: &ID3D11Device,
    filter: D3D11_FILTER,
) -> GpuResult<ID3D11SamplerState> {
    let sampler_desc = D3D11_SAMPLER_DESC {
        Filter: filter,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MipLODBias: 0.0,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_ALWAYS,
        BorderColor: [0.0; 4],
        MinLOD: 0.0,
        MaxLOD: 0.0,
    };
    let mut sampler = None;
    // SAFETY: 采样器描述只读；接口由返回结构体持有。
    unsafe {
        device.CreateSamplerState(&sampler_desc, Some(&mut sampler))?;
    }
    sampler.ok_or_else(|| other_error("CreateSamplerState 未返回采样器"))
}

fn create_texture_srv(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> GpuResult<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| other_error("纹理尺寸溢出"))?;
    if pixels.len() < expected {
        return Err(other_error(format!(
            "纹理像素不足：{} < {}",
            pixels.len(),
            expected
        )));
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast::<c_void>(),
        SysMemPitch: width
            .checked_mul(4)
            .ok_or_else(|| other_error("纹理行跨度溢出"))?,
        SysMemSlicePitch: 0,
    };
    let mut texture = None;
    // SAFETY: 像素缓冲在调用期间有效；纹理由返回元组与调用方缓存持有。
    unsafe {
        device.CreateTexture2D(&desc, Some(&init), Some(&mut texture))?;
    }
    let texture = texture.ok_or_else(|| other_error("CreateTexture2D 未返回纹理"))?;
    let mut srv = None;
    // SAFETY: 纹理存活；SRV 由返回元组与调用方缓存持有。
    unsafe {
        device.CreateShaderResourceView(&texture, None, Some(&mut srv))?;
    }
    let srv = srv
        .ok_or_else(|| other_error("CreateShaderResourceView 未返回视图"))?;
    Ok((texture, srv))
}

fn swizzle_rb_inplace(pixels: &mut [u8]) {
    for px in pixels.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
}

/// 把带行距的 staging 回读缓冲压成紧凑行（每行只取前 `row_bytes` 字节）。
/// 行距由驱动决定（常大于宽×4），不能假设等于紧凑布局。
fn repack_rows(
    src: &[u8],
    row_pitch: usize,
    row_bytes: usize,
    height: usize,
    out: &mut Vec<u8>,
) -> GpuResult<()> {
    if row_pitch < row_bytes {
        return Err(other_error(format!(
            "GPU staging 行距不足：RowPitch={row_pitch}，需要 ≥{row_bytes}"
        )));
    }
    // D3D11 只保证最后一行前 `row_bytes` 可读，行尾 padding 不在 Map 契约内。
    let needed = if height == 0 {
        0
    } else {
        row_pitch
            .checked_mul(height - 1)
            .and_then(|n| n.checked_add(row_bytes))
            .ok_or_else(|| other_error("GPU 回读行距溢出"))?
    };
    let total = row_bytes
        .checked_mul(height)
        .ok_or_else(|| other_error("GPU 回读总字节数溢出"))?;
    if src.len() < needed {
        return Err(other_error(format!(
            "GPU staging 数据不足：{} < {needed}",
            src.len()
        )));
    }
    out.clear();
    out.resize(total, 0);
    for row in 0..height {
        let s = row * row_pitch;
        let d = row * row_bytes;
        out[d..d + row_bytes].copy_from_slice(&src[s..s + row_bytes]);
    }
    Ok(())
}

fn ensure_quad_room(vertices: &[SpriteVertex]) -> GpuResult<()> {
    ensure_vertex_room(vertices, 6)
}

fn ensure_vertex_room(vertices: &[SpriteVertex], additional: usize) -> GpuResult<()> {
    if vertices.len() + additional > MAX_SPRITE_VERTICES {
        return Err(other_error(format!(
            "单帧顶点数超过GPU 渲染上限 {MAX_SPRITE_VERTICES}"
        )));
    }
    Ok(())
}

fn push_batch(
    batches: &mut Vec<DrawBatch>,
    start: u32,
    count: u32,
    srv: &ID3D11ShaderResourceView,
    point: bool,
    plus: bool,
    circle: bool,
) {
    if let Some(last) = batches.last_mut() {
        if last.start + last.count == start
            && last.point == point
            && last.plus == plus
            && last.circle == circle
            && last.srv.as_raw() == srv.as_raw()
        {
            last.count += count;
            return;
        }
    }
    batches.push(DrawBatch {
        start,
        count,
        srv: srv.clone(),
        point,
        plus,
        circle,
    });
}

fn premultiply_color(color: Argb, alpha_mul: f32) -> [f32; 4] {
    let a = (color.a() as f32 / 255.0 * alpha_mul).clamp(0.0, 1.0);
    [
        color.r() as f32 / 255.0 * a,
        color.g() as f32 / 255.0 * a,
        color.b() as f32 / 255.0 * a,
        a,
    ]
}

fn solid_paint(paint: &DrawPaint) -> GpuResult<Argb> {
    match paint {
        DrawPaint::Solid(argb, DrawBlendMode::SourceOver) => Ok(*argb),
        _ => Err(other_error("E3.3 GPU 渲染当前只支持 SourceOver 纯色 Paint")),
    }
}

fn blend_is_plus(blend: DrawBlend) -> GpuResult<bool> {
    match blend {
        DrawBlend::SourceOver => Ok(false),
        DrawBlend::Plus => Ok(true),
        DrawBlend::Clear => Err(other_error(
            "GPU 渲染暂不支持 Clear 混合（聚光灯等需后续实现或 CPU 回退）",
        )),
    }
}

/// 与 windui 的 `align_to_device` 同口径：矩形边缘吸到物理像素整数边界，`.5` 向正无穷。
/// CPU 光栅会把 `Shape::Rect` 的每个 `fill_rect` 这样对齐；GPU 若用未对齐的顶点坐标，
/// 1px 的键盘青色描边会整行错位（E3.4 同帧对照发现的首个真实差异）。
fn snap_phys(value: f32) -> f32 {
    let rounded = value.round();
    if rounded - value == -0.5 {
        rounded + 1.0
    } else {
        rounded
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_solid_quad(
    vertices: &mut Vec<SpriteVertex>,
    batches: &mut Vec<DrawBatch>,
    white_srv: &ID3D11ShaderResourceView,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: [f32; 4],
    plus: bool,
    dpi: f32,
    window_w: f32,
    window_h: f32,
) -> GpuResult<()> {
    if w <= 0.0 || h <= 0.0 {
        return Ok(());
    }
    // CPU 的 `SkiaCanvas::fill_rect` 在逻辑坐标 → 物理像素时先按 `align_to_device`
    // 对齐；这里直接对齐到窗口物理像素。四个边分别取整，再还原宽高。
    let x0 = snap_phys(x * dpi);
    let y0 = snap_phys(y * dpi);
    let x1 = snap_phys((x + w) * dpi);
    let y1 = snap_phys((y + h) * dpi);
    let (pw, ph) = (x1 - x0, y1 - y0);
    if pw <= 0.0 || ph <= 0.0 {
        return Ok(());
    }
    ensure_quad_room(vertices)?;
    let start = u32::try_from(vertices.len()).map_err(|_| other_error("顶点数量溢出"))?;
    push_sprite_quad(
        vertices,
        x0,
        y0,
        pw,
        ph,
        0.0,
        color,
        window_w,
        window_h,
    );
    push_batch(batches, start, 6, white_srv, true, plus, false);
    Ok(())
}

/// 圆形的抗锯齿由像素着色器按 SDF 完成；这里只发覆盖圆外接框的 quad，
/// uv 取 0..1 供着色器还原 -1..1 的局部坐标。
#[allow(clippy::too_many_arguments)]
fn emit_fill_circle(
    vertices: &mut Vec<SpriteVertex>,
    batches: &mut Vec<DrawBatch>,
    white_srv: &ID3D11ShaderResourceView,
    cx: f32,
    cy: f32,
    radius: f32,
    color: [f32; 4],
    plus: bool,
    dpi: f32,
    window_w: f32,
    window_h: f32,
) -> GpuResult<()> {
    // partial_cmp 而非 `radius <= 0.0`：NaN 时旧写法 `!(radius > 0.0)` 为真，必须保持。
    if radius.partial_cmp(&0.0) != Some(Ordering::Greater) {
        return Ok(());
    }
    ensure_quad_room(vertices)?;
    let start = u32::try_from(vertices.len()).map_err(|_| other_error("顶点数量溢出"))?;
    let r = radius * dpi;
    push_sprite_quad(
        vertices,
        cx * dpi - r,
        cy * dpi - r,
        2.0 * r,
        2.0 * r,
        0.0,
        color,
        window_w,
        window_h,
    );
    push_batch(batches, start, 6, white_srv, true, plus, true);
    Ok(())
}

fn polygon_is_convex(points: &[(f32, f32)]) -> bool {
    let n = points.len();
    if n < 3 {
        return false;
    }
    let mut sign = 0.0_f32;
    for i in 0..n {
        let a = points[i];
        let b = points[(i + 1) % n];
        let c = points[(i + 2) % n];
        let cross = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
        if cross.abs() <= 1e-5 {
            continue;
        }
        if sign == 0.0 {
            sign = cross;
        } else if sign * cross < 0.0 {
            return false;
        }
    }
    true
}

/// 闭合凸多边形的 Fill：从首点做三角扇。CPU 的 `fill_polygon` 支持任意
/// 路径（含非凸），GPU 渲染只接受凸多边形，非凸立即报错以免静默画错。
#[allow(clippy::too_many_arguments)]
fn emit_fill_polygon(
    vertices: &mut Vec<SpriteVertex>,
    batches: &mut Vec<DrawBatch>,
    white_srv: &ID3D11ShaderResourceView,
    points: &[(f32, f32)],
    color: [f32; 4],
    plus: bool,
    dpi: f32,
    window_w: f32,
    window_h: f32,
) -> GpuResult<()> {
    if points.len() < 3 {
        return Ok(());
    }
    if !polygon_is_convex(points) {
        return Err(other_error("GPU 渲染暂不支持非凸 Polyline Fill"));
    }
    let extra = (points.len() - 2)
        .checked_mul(3)
        .ok_or_else(|| other_error("多边形顶点数溢出"))?;
    ensure_vertex_room(vertices, extra)?;
    let start = u32::try_from(vertices.len()).map_err(|_| other_error("顶点数量溢出"))?;
    let mut push = |x: f32, y: f32| {
        let px = x * dpi;
        let py = y * dpi;
        vertices.push(SpriteVertex {
            pos: [
                px / window_w * 2.0 - 1.0,
                1.0 - py / window_h * 2.0,
            ],
            uv: [0.0, 0.0],
            color,
        });
    };
    let first = points[0];
    for i in 1..(points.len() - 1) {
        push(first.0, first.1);
        push(points[i].0, points[i].1);
        push(points[i + 1].0, points[i + 1].1);
    }
    push_batch(batches, start, extra as u32, white_srv, true, plus, false);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn rasterize_label(
    engine: &mut DWriteEngine,
    view: &GpuFrameView,
    rect: &CoreRect,
    text: &str,
    size_world: f32,
    color: Argb,
    italic: bool,
) -> GpuResult<LabelRaster> {
    let dpi = view.dpi;
    engine.set_scale(dpi);
    let initial_size = view.len(size_world);
    if initial_size.partial_cmp(&0.0) != Some(Ordering::Greater) {
        return Err(other_error("E3.3 标签字号必须为正"));
    }
    let avail = (view.len(rect.w) - TEXT_FIT_PAD * 2.0).max(1.0);
    let mut measure_pixels = vec![0u8; 4];
    let (fitted_size, measured_width, text_w, text_h, ascent) = {
        let mut target = DibTarget::new(&mut measure_pixels, 1, 1);
        let mut canvas = target.make_canvas(&mut *engine, dpi);
        let w0 = canvas
            .measure_text(
                text,
                &TextStyle::new(initial_size).with_italic(italic),
            )
            .w as f32;
        let fitted = if w0 > avail && w0 > 0.0 {
            (initial_size * avail / w0).max(initial_size * MIN_FIT_SCALE)
        } else {
            initial_size
        };
        let style = TextStyle::new(fitted).with_italic(italic);
        let measured = canvas.measure_text(text, &style);
        let line = canvas.text_line_metrics(text, &style);
        (
            fitted,
            measured.w as f32,
            measured.w.max(1),
            line.height().ceil().max(1.0) as i32,
            line.ascent,
        )
    };
    let px_w = (text_w as f32 * dpi).ceil().max(1.0) as u32;
    let px_h = (text_h as f32 * dpi).ceil().max(1.0) as u32;
    let byte_len = (px_w as usize)
        .checked_mul(px_h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| other_error("标签纹理尺寸溢出"))?;
    let mut pixels = vec![0u8; byte_len];
    {
        let mut target = DibTarget::new(&mut pixels, px_w, px_h);
        let mut canvas = target.make_canvas(&mut *engine, dpi);
        let style = TextStyle::new(fitted_size).with_italic(italic);
        canvas.draw_text(
            text,
            Rect::new(0, 0, text_w, text_h),
            Color::rgba(color.r(), color.g(), color.b(), color.a()),
            Align::Start,
            &style,
        );
    }
    swizzle_rb_inplace(&mut pixels);

    let center_x = view.x(rect.x + rect.w * 0.5);
    let center_y = view.y(rect.y + rect.h * 0.5);
    let baseline = center_y + DIGIT_CAP_HEIGHT_EM * 0.5 * fitted_size;
    let logical_x = (center_x - measured_width / 2.0).round() as i32;
    let logical_y = (baseline - ascent).round() as i32;
    Ok(LabelRaster {
        width: px_w,
        height: px_h,
        pixels,
        dest_x: logical_x as f32 * dpi,
        dest_y: logical_y as f32 * dpi,
    })
}

#[allow(clippy::too_many_arguments)]
fn push_sprite_quad(
    vertices: &mut Vec<SpriteVertex>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    angle_turns: f32,
    color: [f32; 4],
    window_w: f32,
    window_h: f32,
) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let hw = w * 0.5;
    let hh = h * 0.5;
    let angle = angle_turns * std::f32::consts::TAU;
    let (sin, cos) = angle.sin_cos();
    let rotate = |dx: f32, dy: f32| -> [f32; 2] {
        [
            cx + dx * cos - dy * sin,
            cy + dx * sin + dy * cos,
        ]
    };
    let p0 = rotate(-hw, -hh);
    let p1 = rotate(hw, -hh);
    let p2 = rotate(hw, hh);
    let p3 = rotate(-hw, hh);
    let points = [p0, p1, p2, p3];
    let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let indices = [0usize, 1, 2, 0, 2, 3];
    for index in indices {
        let [px, py] = points[index];
        let nx = px / window_w * 2.0 - 1.0;
        let ny = 1.0 - py / window_h * 2.0;
        vertices.push(SpriteVertex {
            pos: [nx, ny],
            uv: uvs[index],
            color,
        });
    }
}

fn command_name(cmd: &DrawCmd) -> &'static str {
    match cmd {
        DrawCmd::Fill { .. } => "Fill",
        DrawCmd::Stroke { .. } => "Stroke",
        DrawCmd::PushAlpha(_) => "PushAlpha",
        DrawCmd::PopAlpha => "PopAlpha",
        DrawCmd::Clear(_) => "Clear",
        DrawCmd::Image { .. } => "Image",
        DrawCmd::Text { .. } => "Text",
        DrawCmd::TextCentered { .. } => "TextCentered",
        DrawCmd::TextInBox { .. } => "TextInBox",
    }
}

fn premultiply_bgra(image: &RgbaBitmap) -> Vec<u8> {
    let mut out = vec![0u8; image.rgba.len()];
    for (src, dst) in image.rgba.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
        let alpha = src[3] as u32;
        let r = (src[0] as u32 * alpha + 127) / 255;
        let g = (src[1] as u32 * alpha + 127) / 255;
        let b = (src[2] as u32 * alpha + 127) / 255;
        dst[0] = b as u8;
        dst[1] = g as u8;
        dst[2] = r as u8;
        dst[3] = src[3];
    }
    out
}

fn compile_shader(
    source: &str,
    source_name: PCSTR,
    entry: PCSTR,
    target: PCSTR,
) -> GpuResult<Vec<u8>> {
    let mut blob: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: `source` 在本调用期间有效；D3DCompile 只读取它。
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast::<c_void>(),
            source.len(),
            source_name,
            None,
            None::<&ID3DInclude>,
            entry,
            target,
            0,
            0,
            &mut blob,
            Some(&mut errors),
        )
    };
    if let Err(err) = result {
        let detail = errors.as_ref().map(read_blob_text).unwrap_or_default();
        return Err(other_error(format!("D3DCompile 失败: {err}; {detail}")));
    }
    let blob = blob.ok_or_else(|| other_error("D3DCompile 未返回字节码"))?;
    // SAFETY: D3DCompile 返回的 blob 在本函数中保持存活；指针指向其内部只读缓冲。
    let bytes = unsafe {
        let size = blob.GetBufferSize();
        if size == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), size)
        }
    };
    Ok(bytes.to_vec())
}

fn read_blob_text(blob: &ID3DBlob) -> String {
    // SAFETY: `blob` 在调用方作用域内存活，`GetBufferPointer` 指向其内部缓冲。
    unsafe {
        let size = blob.GetBufferSize();
        if size == 0 {
            return String::new();
        }
        let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), size);
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// 独立的 D3D11 离屏渲染器：持有设备、绘制核心和按帧尺寸缓存的离屏目标。
///
/// 由一个 `Runtime` 惰性创建并跨帧复用；`render_into` 把 `DrawList` 画到内部 BGRA
/// 纹理，再回读为**预乘 RGBA** 写入 `out`。调用方负责在 `Err` 时回退 CPU。
pub(crate) struct GpuOffscreenRenderer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    sprite: SpriteRenderer,
    target: Option<OffscreenTarget>,
}

struct OffscreenTarget {
    width: u32,
    height: u32,
    texture: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    staging: ID3D11Texture2D,
}

impl GpuOffscreenRenderer {
    /// 新建离屏渲染器；硬件先按 FL11.0（SM5），失败再试 FL10.1（SM4）。
    pub(crate) fn new() -> GpuResult<Self> {
        let first = match Self::create(D3D_FEATURE_LEVEL_11_0, b"vs_5_0\0", b"ps_5_0\0") {
            Ok(renderer) => return Ok(renderer),
            Err(err) => err,
        };
        Self::create(D3D_FEATURE_LEVEL_10_1, b"vs_4_0\0", b"ps_4_0\0").map_err(|second| {
            other_error(format!(
                "D3D11 离屏渲染初始化失败（FL11.0: {first}；FL10.1: {second}）"
            ))
        })
    }

    fn create(level: D3D_FEATURE_LEVEL, vs_target: &[u8], ps_target: &[u8]) -> GpuResult<Self> {
        let mut device = None;
        let mut context = None;
        let levels = [level];
        // SAFETY: device 接口由本结构体持有；feature level 数组在调用期间有效。
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device = device.ok_or_else(|| other_error("D3D11CreateDevice 未返回设备"))?;
        let context = context.ok_or_else(|| other_error("D3D11CreateDevice 未返回上下文"))?;
        let vs_bytes = compile_shader(
            SPRITE_VS_SRC,
            PCSTR(c"SPRITE_VS_SRC".as_ptr().cast()),
            PCSTR(c"main".as_ptr().cast()),
            PCSTR(vs_target.as_ptr()),
        )?;
        let ps_bytes = compile_shader(
            SPRITE_PS_SRC,
            PCSTR(c"SPRITE_PS_SRC".as_ptr().cast()),
            PCSTR(c"main".as_ptr().cast()),
            PCSTR(ps_target.as_ptr()),
        )?;
        let circle_ps_bytes = compile_shader(
            SPRITE_CIRCLE_PS_SRC,
            PCSTR(c"SPRITE_CIRCLE_PS_SRC".as_ptr().cast()),
            PCSTR(c"main".as_ptr().cast()),
            PCSTR(ps_target.as_ptr()),
        )?;
        let sprite = SpriteRenderer::new(&device, &vs_bytes, &ps_bytes, &circle_ps_bytes, 1.0)?;
        Ok(Self {
            device,
            context,
            sprite,
            target: None,
        })
    }

    /// 把一帧画到 `size` 的离屏目标，并把预乘 RGBA 写入 `out`。
    ///
    /// `origin` 是世界物理坐标原点（与 `web_out` 的包围盒原点一致）；`scale` 是帧尺寸
    /// 反解出的倍率，同时喂给几何坐标和文字引擎。`out` 会按 `w*h*4` 重填。
    /// 这是浏览器源的既有入口，语义与旧实现逐字段一致：`dpi = scale`、`scale = 1.0`、
    /// 清屏透明。窗口源走 [`render_with_view`](Self::render_with_view)。
    pub(crate) fn render_into(
        &mut self,
        list: &DrawList,
        out: &mut Vec<u8>,
        size: (u32, u32),
        origin: (f32, f32),
        scale: f32,
    ) -> GpuResult<()> {
        self.render_with_view(list, out, size, scale, 1.0, origin, [0.0; 4])
    }

    /// 按显式视口与清屏色把一帧画到 `size` 的离屏目标，并把预乘 RGBA 写入 `out`。
    ///
    /// - `dpi`：文字引擎缩放与最终坐标的物理像素换算（同时进缓存键）。
    /// - `scale`：世界坐标 → 画布逻辑坐标的倍率；`origin` 是世界物理坐标原点，平移为
    ///   `-origin * scale`。
    /// - `clear`：清屏 RGBA（**预乘**语义）。浏览器源透明底用 `[0,0,0,0]`；窗口源用
    ///   不透明色键底 `[bg.r, bg.g, bg.b, 1.0]`——这样输出 α 恒为 1，调用方再经
    ///   `WImage::from_rgba`（会做一次预乘）时是恒等变换，不会二次预乘发暗。
    ///
    /// 窗口源的换算：`x(world) * dpi = (world * scale - origin * scale) * dpi`。取
    /// `dpi = display_dpi`、`scale = 1.0 / world_dpi`、`origin = (vx, vy)` 后等于
    /// `(world - origin) * display_dpi / world_dpi`，与 CPU 路径先 `translate_offset`
    /// （`scale = 1/world_dpi`）再经 windui Canvas ×`display_dpi` 的物理落点同源。
    // 8 个参数是视口/输出的独立字段（list, out, size, dpi, scale, origin, clear + self），
    // 没有自然的子结构可拆；聚成 struct 只会让唯一调用方多一层解包。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_with_view(
        &mut self,
        list: &DrawList,
        out: &mut Vec<u8>,
        size: (u32, u32),
        dpi: f32,
        scale: f32,
        origin: (f32, f32),
        clear: [f32; 4],
    ) -> GpuResult<()> {
        let (width, height) = size;
        if width == 0 || height == 0 {
            return Err(other_error("GPU 离屏渲染尺寸为 0"));
        }
        if !scale.is_finite() || scale <= 0.0 {
            return Err(other_error(format!("GPU 离屏渲染倍率无效：{scale}")));
        }
        if !dpi.is_finite() || dpi <= 0.0 {
            return Err(other_error(format!("GPU 离屏渲染 DPI 无效：{dpi}")));
        }
        if clear.iter().any(|c| !c.is_finite()) {
            return Err(other_error(format!("GPU 离屏清屏色无效：{clear:?}")));
        }
        if draw_list_has_clear(list) {
            return Err(other_error("GPU sprite 不支持 DrawCmd::Clear，回退 CPU"));
        }
        self.ensure_target(width, height)?;
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| other_error("GPU 离屏目标未创建"))?;
        let rtv = target.rtv.clone();
        let texture = target.texture.clone();
        let staging = target.staging.clone();
        // SAFETY: rtv 属于本设备，绘制期间同一 context 不被其它线程使用；绑定后立即按
        // 调用方给定的预乘清屏色清屏（浏览器源透明底、窗口源不透明色键底）。
        unsafe {
            self.context.OMSetRenderTargets(
                Some(&[Some(rtv.clone())]),
                None::<&ID3D11DepthStencilView>,
            );
            self.context.ClearRenderTargetView(&rtv, &clear);
        }
        self.sprite.configure(&self.context, width, height);
        let view = GpuFrameView::new(dpi, scale, origin);
        let drawn = self
            .sprite
            .draw(&self.device, &self.context, list, &view, width, height);
        // SAFETY: 解除绑定与上面的绑定配对；texture 仍由 self 持有。
        unsafe {
            self.context.OMSetRenderTargets(
                None::<&[Option<ID3D11RenderTargetView>]>,
                None::<&ID3D11DepthStencilView>,
            );
        }
        drawn?;
        read_target_into_rgba(&self.context, &texture, &staging, width, height, out)
    }

    fn ensure_target(&mut self, width: u32, height: u32) -> GpuResult<()> {
        if let Some(target) = &self.target {
            if target.width == width && target.height == height {
                return Ok(());
            }
        }
        let texture_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture = None;
        // SAFETY: 描述与当前设备能力兼容；返回接口由本结构体持有。
        unsafe {
            self.device
                .CreateTexture2D(&texture_desc, None, Some(&mut texture))?;
        }
        let texture = texture.ok_or_else(|| other_error("CreateTexture2D 未返回 GPU 离屏目标"))?;
        let mut rtv = None;
        // SAFETY: texture 是可绑定 RT 的 BGRA 纹理；返回视图由本结构体持有。
        unsafe {
            self.device
                .CreateRenderTargetView(&texture, None, Some(&mut rtv))?;
        }
        let rtv = rtv.ok_or_else(|| other_error("CreateRenderTargetView 未返回 GPU 离屏视图"))?;
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging = None;
        // SAFETY: 仅作 CPU 回读，尺寸/格式与目标一致。
        unsafe {
            self.device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))?;
        }
        let staging = staging.ok_or_else(|| other_error("CreateTexture2D 未返回 GPU 回读纹理"))?;
        self.target = Some(OffscreenTarget {
            width,
            height,
            texture,
            rtv,
            staging,
        });
        Ok(())
    }
}

struct MappedStaging<'a> {
    context: &'a ID3D11DeviceContext,
    staging: &'a ID3D11Texture2D,
}

impl Drop for MappedStaging<'_> {
    fn drop(&mut self) {
        // SAFETY: 与构造前的 Map 成功调用配对；无论回读成功还是提前 Err 都解除映射。
        unsafe {
            self.context.Unmap(self.staging, 0);
        }
    }
}

fn read_target_into_rgba(
    context: &ID3D11DeviceContext,
    source: &ID3D11Texture2D,
    staging: &ID3D11Texture2D,
    width: u32,
    height: u32,
    out: &mut Vec<u8>,
) -> GpuResult<()> {
    // SAFETY: source 是本模块的离屏 RT（BGRA8、与 staging 同尺寸）；staging 可 CPU 读。
    unsafe {
        let dst: ID3D11Resource = staging.cast()?;
        let src: ID3D11Resource = source.cast()?;
        context.CopyResource(Some(&dst), Some(&src));
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: staging 以 CPU 可读 Usage 创建；Map 成功后指针在 Unmap 前有效。
    unsafe {
        context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
    }
    let _unmap = MappedStaging { context, staging };
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| other_error("GPU 回读行字节数溢出"))?;
    let row_pitch = mapped.RowPitch as usize;
    if mapped.pData.is_null() {
        return Err(other_error("GPU staging 映射为空"));
    }
    let rows = height as usize;
    let span = if rows == 0 {
        0
    } else {
        row_pitch
            .checked_mul(rows - 1)
            .and_then(|n| n.checked_add(row_bytes))
            .ok_or_else(|| other_error("GPU 回读行距溢出"))?
    };
    // SAFETY: Map 成功只保证 (height-1)*RowPitch + width*4 字节可读；不含末行行尾填充。
    let mapped_bytes = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), span) };
    repack_rows(mapped_bytes, row_pitch, row_bytes, rows, out)?;
    swizzle_rb_inplace(out);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_view_maps_origin_and_extent() {
        let view = GpuFrameView {
            dpi: 2.0,
            scale: 1.0,
            dx: -100.0,
            dy: -50.0,
        };
        assert_eq!(view.x(200.0), 100.0);
        assert_eq!(view.y(100.0), 50.0);
        assert_eq!(view.len(10.0), 10.0);
    }

    /// 窗口源：`dpi=1.5`，世界 → 逻辑按 `1/1.5`，原点 (100, 50) 世界物理像素。
    /// 逻辑坐标乘回 `dpi` 后必须落回世界 − 原点的物理像素上（与 CPU 路径同源）。
    #[test]
    fn window_view_maps_world_to_physical_pixels() {
        let view = GpuFrameView::new(1.5, 1.0 / 1.5, (100.0, 50.0));
        assert!((view.x(200.0) * view.dpi - 100.0).abs() < 1e-4);
        assert!((view.y(100.0) * view.dpi - 50.0).abs() < 1e-4);
        assert!((view.len(30.0) * view.dpi - 30.0).abs() < 1e-4);
        // 与计划里手写 view 的字段等价：dx=-100/1.5、dy=-50/1.5。
        let plan = GpuFrameView {
            dpi: 1.5,
            scale: 1.0 / 1.5,
            dx: -100.0 / 1.5,
            dy: -50.0 / 1.5,
        };
        assert!((view.x(200.0) - plan.x(200.0)).abs() < 1e-5);
        assert!((view.y(100.0) - plan.y(100.0)).abs() < 1e-5);
        assert!((view.len(30.0) - plan.len(30.0)).abs() < 1e-5);
    }

    /// 浏览器源：`render_into` 的旧映射必须仍是 `x = world − origin`、`len = world 长度`。
    #[test]
    fn browser_view_keeps_legacy_render_into_mapping() {
        let view = GpuFrameView::new(2.0, 1.0, (100.0, 50.0));
        assert_eq!(view.x(200.0), 100.0);
        assert_eq!(view.y(100.0), 50.0);
        assert_eq!(view.len(10.0), 10.0);
    }

    #[test]
    fn premultiply_color_scales_rgb_by_alpha() {
        let color = premultiply_color(Argb::new(128, 255, 128, 40), 1.0);
        let alpha = 128.0 / 255.0;
        assert!((color[0] - alpha).abs() < 0.001);
        assert!((color[1] - (128.0 / 255.0) * alpha).abs() < 0.001);
        assert!((color[2] - (40.0 / 255.0) * alpha).abs() < 0.001);
        assert!((color[3] - alpha).abs() < 0.001);
    }

    #[test]
    fn polygon_convexity_rejects_concavity() {
        let square = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        assert!(polygon_is_convex(&square));
        let concave = [
            (0.0, 0.0),
            (2.0, 0.0),
            (2.0, 2.0),
            (1.0, 1.0),
            (0.0, 2.0),
        ];
        assert!(!polygon_is_convex(&concave));
    }

    #[test]
    fn vertex_capacity_is_small_and_overflow_is_rejected() {
        // 直播输出只需桌宠+键盘；动态顶点缓冲从 65,536 缩到 16,384 个顶点，
        // 每个 32B，常驻约 0.5 MiB（旧值 2 MiB）。超限走既有回退，不静默丢图。
        assert_eq!(std::mem::size_of::<SpriteVertex>(), 32);
        assert_eq!(MAX_SPRITE_VERTICES, 16_384);
        assert!(ensure_vertex_room(&[], MAX_SPRITE_VERTICES).is_ok());
        assert!(ensure_vertex_room(&[], MAX_SPRITE_VERTICES + 1).is_err());
    }

    // ── r7b（低-3）：可纯测 helper 的直接单测；GPU 设备上下文仍交给离屏探针。 ──

    #[test]
    fn r7b_label_cache_key_covers_every_raster_input() {
        let view = GpuFrameView::new(2.0, 0.5, (10.0, 20.0));
        let rect = CoreRect::new(1.0, 2.0, 30.0, 40.0);
        let color = Argb::new(1, 2, 3, 4);
        let base = label_key(&view, &rect, "hi", 12.0, color, false);
        assert_eq!(base, label_key(&view, &rect, "hi", 12.0, color, false));
        assert_ne!(base, label_key(&view, &rect, "hello", 12.0, color, false));
        assert_ne!(base, label_key(&view, &rect, "hi", 13.0, color, false));
        assert_ne!(
            base,
            label_key(&view, &rect, "hi", 12.0, Argb::new(1, 2, 3, 5), false)
        );
        assert_ne!(base, label_key(&view, &rect, "hi", 12.0, color, true));
        let taller = CoreRect::new(1.0, 2.0, 30.0, 41.0);
        assert_ne!(base, label_key(&view, &taller, "hi", 12.0, color, false));
        let other_view = GpuFrameView::new(2.5, 0.5, (10.0, 20.0));
        assert_ne!(base, label_key(&other_view, &rect, "hi", 12.0, color, false));
    }

    #[test]
    fn r7b_batch_point_only_for_unrotated_nearest_images() {
        assert!(image_batch_point(true, 0.0));
        assert!(!image_batch_point(true, 0.001));
        assert!(!image_batch_point(false, 0.0));
        assert!(!image_batch_point(true, -0.5));
    }

    #[test]
    fn r7b_combined_alpha_clamps() {
        assert_eq!(combined_alpha(1.0, 1.0), 1.0);
        assert_eq!(combined_alpha(0.5, 0.5), 0.25);
        assert_eq!(combined_alpha(2.0, 1.0), 1.0);
        assert_eq!(combined_alpha(-1.0, 1.0), 0.0);
    }

    #[test]
    fn r7b_repack_rows_drops_pitch_padding() {
        // 2 行、每行有效 8 字节、行距 12 字节：只保留每行前 8 字节。
        let src = [
            1, 2, 3, 4, 5, 6, 7, 8, 0xEE, 0xEE, 0xEE, 0xEE, 11, 12, 13, 14, 15, 16, 17, 18, 0xEE,
            0xEE, 0xEE, 0xEE,
        ];
        let mut out = vec![0xFF; 3];
        repack_rows(&src, 12, 8, 2, &mut out).expect("行距足够");
        assert_eq!(
            out,
            vec![1, 2, 3, 4, 5, 6, 7, 8, 11, 12, 13, 14, 15, 16, 17, 18]
        );
        // 行距小于有效行宽 → 报错且不改动 out。
        let mut out2 = vec![9];
        assert!(repack_rows(&src, 4, 8, 2, &mut out2).is_err());
        assert_eq!(out2, vec![9]);
        // 源数据不足 → 报错。
        assert!(repack_rows(&src[..10], 12, 8, 2, &mut vec![]).is_err());
        // Map 只保证最后一行有效字节：(2-1)*12 + 8 = 20；末尾 4 字节 padding 不可读。
        let mut out4 = vec![0xFF; 3];
        repack_rows(&src[..20], 12, 8, 2, &mut out4).expect("仅末行有效字节也应成功");
        assert_eq!(
            out4,
            vec![1, 2, 3, 4, 5, 6, 7, 8, 11, 12, 13, 14, 15, 16, 17, 18]
        );
        assert!(repack_rows(&src[..19], 12, 8, 2, &mut vec![]).is_err());
        // 零高度 → 空输出。
        let mut out3 = vec![1];
        repack_rows(&[], 0, 0, 0, &mut out3).expect("零高度");
        assert!(out3.is_empty());
    }

    #[test]
    fn r7b_swizzle_rb_is_channel_swap_only() {
        let mut px = [10u8, 20, 30, 40, 50, 60, 70, 80];
        swizzle_rb_inplace(&mut px);
        assert_eq!(px, [30, 20, 10, 40, 70, 60, 50, 80]);
        // 非 4 字节整倍数的尾巴不动（chunks_exact_mut 语义）。
        let mut tail = [1u8, 2, 3, 4, 5];
        swizzle_rb_inplace(&mut tail);
        assert_eq!(tail, [3, 2, 1, 4, 5]);
    }

    #[test]
    fn r7b_snap_phys_rounds_half_up() {
        assert_eq!(snap_phys(1.4), 1.0);
        assert_eq!(snap_phys(1.5), 2.0);
        assert_eq!(snap_phys(1.6), 2.0);
        assert_eq!(snap_phys(0.5), 1.0);
        // 与 windui 同口径：.5 向正无穷（round 半远离零 + 负半档补 1）。
        assert_eq!(snap_phys(-0.5), 0.0);
        assert_eq!(snap_phys(-1.5), -1.0);
    }

    #[test]
    fn r7b_premultiply_bgra_swaps_and_scales() {
        let img = RgbaBitmap::new(2, 1, vec![200, 100, 50, 128, 10, 20, 30, 255]).unwrap();
        let out = premultiply_bgra(&img);
        // R=200×128/255≈100、G≈50、B≈25；输出字节序是 BGRA。
        assert_eq!(out[0], 25);
        assert_eq!(out[1], 50);
        assert_eq!(out[2], 100);
        assert_eq!(out[3], 128);
        assert_eq!(&out[4..], &[30, 20, 10, 255]);
    }

    /// P3-2：只含 Clear 的列表必须被纯判定识别，才能在无设备时也证明
    /// `render_with_view` 的早期校验会触发（GPU 路径不支持 Clear，交给 CPU 回退）。
    #[test]
    fn clear_command_is_detected_for_cpu_fallback() {
        let mut list = DrawList::new();
        assert!(!draw_list_has_clear(&list), "空列表不应判为含 Clear");
        list.push(DrawCmd::Clear(CoreRect::new(0.0, 0.0, 8.0, 8.0)));
        assert!(draw_list_has_clear(&list), "只含 Clear 的列表必须判为真");
    }

    #[test]
    fn gpu_pixel_art_prescale_matches_cpu_render_boundaries() {
        let uhd_foot = RgbaBitmap::new(192, 96, vec![0; 192 * 96 * 4]).unwrap();
        assert!(needs_gpu_prescale(&uhd_foot, 80, 40), "UHD 脚图缩到屏幕尺寸必须先 Lanczos 预滤波");
        assert!(needs_gpu_prescale(&uhd_foot, 144, 72), "非整数倍放大不能直接最近邻");
        assert!(!needs_gpu_prescale(&uhd_foot, 384, 192), "整数倍放大保持像素级最近邻");
        assert!(!needs_gpu_prescale(&uhd_foot, 192, 96), "1:1 不重采样");
        let small = RgbaBitmap::new(72, 36, vec![0; 72 * 36 * 4]).unwrap();
        assert!(!needs_gpu_prescale(&small, 216, 108), "3× 最近邻放大仍保持硬边");
        assert!(needs_gpu_prescale(&small, 180, 90), "2.5× 非整数放大需要抗锯齿预滤波");
    }
}
