//! Native Windows compositor candidate, kept separate from Slint's HWND.
//!
//! `GaussianBackdrop` owns an actual Windows.UI.Composition effect graph:
//! backdrop -> Direct2D GaussianBlur -> SpriteVisual. Radius is an animatable
//! effect property, opacity is a distinct visual property. Creating/probing the
//! graph does not attach it to a window or expose desktop pixels to this app.
//! A dedicated transparent composition host can attach `visual()` later; the
//! existing Slint software-painted HWND must not be used without a layer plan.

use std::sync::Mutex;
use windows::{
    core::{implement, Error, Interface, Result, HSTRING, PCWSTR},
    Foundation::{IPropertyValue, PropertyValue},
    Graphics::Effects::{
        IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectSource_Impl, IGraphicsEffect_Impl,
    },
    Win32::{
        Foundation::E_INVALIDARG,
        Graphics::Direct2D::CLSID_D2D1GaussianBlur,
        System::WinRT::Graphics::Direct2D::{
            IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
            GRAPHICS_EFFECT_PROPERTY_MAPPING, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
        },
    },
    UI::Composition::{
        CompositionEffectBrush, CompositionEffectSourceParameter, CompositionGeometricClip,
        CompositionGetValueStatus, CompositionRoundedRectangleGeometry, Compositor, SpriteVisual,
    },
};
use windows_numerics::Vector2;

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct GaussianEffect {
    name: Mutex<HSTRING>,
    source: IGraphicsEffectSource,
    sigma: f32,
}

impl IGraphicsEffectSource_Impl for GaussianEffect_Impl {}
impl IGraphicsEffect_Impl for GaussianEffect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.lock().unwrap().clone())
    }
    fn SetName(&self, name: &HSTRING) -> Result<()> {
        *self.name.lock().unwrap() = name.clone();
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for GaussianEffect_Impl {
    fn GetEffectId(&self) -> Result<windows::core::GUID> {
        Ok(CLSID_D2D1GaussianBlur)
    }
    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        if index.is_null() || mapping.is_null() || name.is_null() {
            return Err(Error::from(E_INVALIDARG));
        }
        // The WinRT interop ABI requires writable out pointers here. Property
        // names originate in the compositor; we only expose BlurAmount.
        if unsafe { name.to_string()? } != "BlurAmount" {
            return Err(Error::from(E_INVALIDARG));
        }
        unsafe {
            *index = 0;
            *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT;
        }
        Ok(())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(3)
    }
    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        match index {
            0 => PropertyValue::CreateSingle(self.sigma)?.cast(),
            1 => PropertyValue::CreateUInt32(1)?.cast(), // balanced optimization
            2 => PropertyValue::CreateUInt32(1)?.cast(), // hard border
            _ => Err(Error::from(E_INVALIDARG)),
        }
    }
    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        if index != 0 {
            return Err(Error::from(E_INVALIDARG));
        }
        Ok(self.source.clone())
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

pub struct GaussianBackdrop {
    brush: CompositionEffectBrush,
    visual: SpriteVisual,
    rounded_geometry: CompositionRoundedRectangleGeometry,
    rounded_clip: CompositionGeometricClip,
}

impl GaussianBackdrop {
    /// Build a real compositor effect graph without attaching it to any HWND.
    /// The caller owns the thread's DispatcherQueue and Compositor lifetime.
    pub fn new(compositor: &Compositor, sigma: f32, opacity: f32) -> Result<Self> {
        validate(sigma, opacity)?;
        let source = CompositionEffectSourceParameter::Create(&HSTRING::from("backdrop"))?;
        let effect: IGraphicsEffect = GaussianEffect {
            name: Mutex::new(HSTRING::from("blur")),
            source: source.cast()?,
            sigma,
        }
        .into();
        let names =
            windows_collections::IIterable::<HSTRING>::from(vec![HSTRING::from("blur.BlurAmount")]);
        let factory = compositor.CreateEffectFactoryWithProperties(&effect, &names)?;
        let brush = factory.CreateBrush()?;
        brush.SetSourceParameter(
            &HSTRING::from("backdrop"),
            &compositor.CreateHostBackdropBrush()?,
        )?;
        let visual = compositor.CreateSpriteVisual()?;
        visual.SetBrush(&brush)?;
        visual.SetOpacity(opacity)?;
        let rounded_geometry = compositor.CreateRoundedRectangleGeometry()?;
        let rounded_clip = compositor.CreateGeometricClipWithGeometry(&rounded_geometry)?;
        let graph = Self {
            brush,
            visual,
            rounded_geometry,
            rounded_clip,
        };
        graph.set_sigma(sigma)?;
        Ok(graph)
    }

    /// Gaussian standard deviation in composition pixels (physical pixels for
    /// the unscaled DesktopWindowTarget); do not reinterpret this as alpha.
    pub fn set_sigma(&self, sigma: f32) -> Result<()> {
        validate(sigma, 1.0)?;
        self.brush
            .Properties()?
            .InsertScalar(&HSTRING::from("blur.BlurAmount"), sigma)
    }

    pub fn set_opacity(&self, opacity: f32) -> Result<()> {
        validate(0.0, opacity)?;
        self.visual.SetOpacity(opacity)
    }

    /// Clip the final blurred output, rather than its sampled input, so edges
    /// retain their Gaussian neighbourhood without leaking into square corners.
    /// The integration supplies 12 DIP converted using the foreground HWND DPI.
    pub fn set_bounds(&self, width: f32, height: f32, corner_radius: f32) -> Result<()> {
        if !width.is_finite()
            || !height.is_finite()
            || !corner_radius.is_finite()
            || width <= 0.0
            || height <= 0.0
            || corner_radius < 0.0
        {
            return Err(Error::from(E_INVALIDARG));
        }
        let size = Vector2 {
            X: width,
            Y: height,
        };
        let radius = corner_radius.min(width * 0.5).min(height * 0.5);
        self.rounded_geometry.SetSize(size)?;
        self.rounded_geometry.SetCornerRadius(Vector2 {
            X: radius,
            Y: radius,
        })?;
        self.visual.SetSize(size)?;
        self.visual.SetClip(&self.rounded_clip)
    }

    pub fn readback(&self) -> Result<(f32, f32)> {
        let mut sigma = -1.0;
        let status = self
            .brush
            .Properties()?
            .TryGetScalar(&HSTRING::from("blur.BlurAmount"), &mut sigma)?;
        if status != CompositionGetValueStatus::Succeeded {
            return Err(Error::from(E_INVALIDARG));
        }
        Ok((sigma, self.visual.Opacity()?))
    }

    pub fn visual(&self) -> &SpriteVisual {
        &self.visual
    }
}

fn validate(sigma: f32, opacity: f32) -> Result<()> {
    if !sigma.is_finite()
        || !(0.0..=40.0).contains(&sigma)
        || !opacity.is_finite()
        || !(0.0..=1.0).contains(&opacity)
    {
        Err(Error::from(E_INVALIDARG))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::validate;

    #[test]
    fn physical_sigma_is_capped_without_coupling_opacity() {
        assert!(validate(40.0, 0.0).is_ok());
        assert!(validate(40.0, 1.0).is_ok());
        for sigma in [-1.0, 40.01, f32::NAN, f32::INFINITY] {
            assert!(validate(sigma, 0.5).is_err());
        }
        assert!(validate(20.0, -0.01).is_err());
        assert!(validate(20.0, 1.01).is_err());
    }
}
