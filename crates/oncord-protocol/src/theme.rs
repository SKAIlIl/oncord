use crate::models::ThemePreset;

/// Parses `#RRGGBB` hex colors into `(r, g, b)` bytes.
pub fn parse_hex_color(hex: &str) -> Result<(u8, u8, u8), String> {
    let s = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if s.len() != 6 {
        return Err(format!("Mã màu không hợp lệ (cần dạng #RRGGBB): '{hex}'"));
    }
    let r = u8::from_str_radix(&s[0..2], 16).map_err(|_| format!("Mã đỏ không hợp lệ: '{hex}'"))?;
    let g = u8::from_str_radix(&s[2..4], 16).map_err(|_| format!("Mã lục không hợp lệ: '{hex}'"))?;
    let b = u8::from_str_radix(&s[4..6], 16).map_err(|_| format!("Mã lam không hợp lệ: '{hex}'"))?;
    Ok((r, g, b))
}

fn srgb_to_linear(c: u8) -> f64 {
    let v = (c as f64) / 255.0;
    if v <= 0.03928 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Computes WCAG 2.1 relative luminance for an RGB color.
pub fn relative_luminance(rgb: (u8, u8, u8)) -> f64 {
    0.2126 * srgb_to_linear(rgb.0) + 0.7152 * srgb_to_linear(rgb.1) + 0.0722 * srgb_to_linear(rgb.2)
}

/// Computes WCAG 2.1 contrast ratio (1.0 ..= 21.0).
pub fn contrast_ratio(c1: (u8, u8, u8), c2: (u8, u8, u8)) -> f64 {
    let l1 = relative_luminance(c1);
    let l2 = relative_luminance(c2);
    let (lighter, darker) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
    (lighter + 0.05) / (darker + 0.05)
}

/// Validates a custom `ThemePreset` before saving/importing so users never accidentally
/// apply unreadable contrast, invalid hex codes, or out-of-range geometry tokens.
pub fn validate_theme_preset(preset: &ThemePreset) -> Result<(), String> {
    if preset.schema_version != 1 {
        return Err(format!(
            "Phiên bản cấu hình theme không được hỗ trợ: {}",
            preset.schema_version
        ));
    }
    if preset.name.trim().is_empty() || preset.name.len() > 48 {
        return Err("Tên theme phải từ 1 đến 48 ký tự.".into());
    }
    if !matches!(preset.mode.as_str(), "dark" | "light" | "system") {
        return Err("Chế độ theme phải là 'dark', 'light' hoặc 'system'.".into());
    }
    if !matches!(preset.density.as_str(), "compact" | "cozy" | "spacious") {
        return Err("Mật độ giao diện phải là 'compact', 'cozy' hoặc 'spacious'.".into());
    }
    if preset.radius_px > 20 {
        return Err("Độ bo góc phải nằm trong khoảng 0..=20 px.".into());
    }
    if !(12..=20).contains(&preset.font_size_px) {
        return Err("Kích thước chữ phải nằm trong khoảng 12..=20 px.".into());
    }
    if !(0.80..=1.0).contains(&preset.window_opacity) {
        return Err("Độ trong suốt cửa sổ phải nằm trong khoảng 0.80..=1.0.".into());
    }

    let bg1 = parse_hex_color(&preset.bg_primary)?;
    let bg2 = parse_hex_color(&preset.bg_secondary)?;
    let _bg3 = parse_hex_color(&preset.bg_tertiary)?;
    let txt = parse_hex_color(&preset.text_primary)?;
    let muted = parse_hex_color(&preset.text_muted)?;
    let _primary = parse_hex_color(&preset.primary_color)?;
    let _accent = parse_hex_color(&preset.accent_color)?;

    let primary_contrast = contrast_ratio(bg1, txt);
    if primary_contrast < 4.5 {
        return Err(format!(
            "Độ tương phản chữ chính / nền chính quá thấp ({primary_contrast:.2}:1 < 4.5:1 chuẩn WCAG AA)."
        ));
    }
    let secondary_contrast = contrast_ratio(bg2, txt);
    if secondary_contrast < 4.5 {
        return Err(format!(
            "Độ tương phản chữ chính / nền phụ quá thấp ({secondary_contrast:.2}:1 < 4.5:1 chuẩn WCAG AA)."
        ));
    }
    let muted_contrast = contrast_ratio(bg1, muted);
    if muted_contrast < 3.0 {
        return Err(format!(
            "Độ tương phản chữ phụ / nền chính quá thấp ({muted_contrast:.2}:1 < 3.0:1)."
        ));
    }

    Ok(())
}

impl ThemePreset {
    pub fn default_dark() -> Self {
        Self {
            schema_version: 1,
            id: "oncord-obsidian".into(),
            name: "Oncord Obsidian (Mặc định)".into(),
            mode: "dark".into(),
            primary_color: "#38bdf8".into(),
            accent_color: "#22c55e".into(),
            bg_primary: "#0f172a".into(),
            bg_secondary: "#1e293b".into(),
            bg_tertiary: "#090d16".into(),
            text_primary: "#f8fafc".into(),
            text_muted: "#94a3b8".into(),
            radius_px: 8,
            density: "cozy".into(),
            font_size_px: 14,
            window_opacity: 1.0,
            reduce_motion: false,
        }
    }

    pub fn default_light() -> Self {
        Self {
            schema_version: 1,
            id: "oncord-daylight".into(),
            name: "Oncord Daylight".into(),
            mode: "light".into(),
            primary_color: "#0284c7".into(),
            accent_color: "#16a34a".into(),
            bg_primary: "#ffffff".into(),
            bg_secondary: "#f1f5f9".into(),
            bg_tertiary: "#e2e8f0".into(),
            text_primary: "#0f172a".into(),
            text_muted: "#475569".into(),
            radius_px: 8,
            density: "cozy".into(),
            font_size_px: 14,
            window_opacity: 1.0,
            reduce_motion: false,
        }
    }

    /// Exports validated JSON representation for theme sharing/backup.
    pub fn to_validated_json(&self) -> Result<String, String> {
        validate_theme_preset(self)?;
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }

    /// Imports and validates a theme preset from JSON.
    pub fn from_validated_json(raw: &str) -> Result<Self, String> {
        let preset: Self =
            serde_json::from_str(raw).map_err(|e| format!("JSON theme không hợp lệ: {e}"))?;
        validate_theme_preset(&preset)?;
        Ok(preset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_themes_pass_wcag_aa_and_roundtrip_json() {
        let dark = ThemePreset::default_dark();
        let json = dark.to_validated_json().expect("dark theme valid");
        let parsed = ThemePreset::from_validated_json(&json).expect("roundtrip valid");
        assert_eq!(parsed.id, "oncord-obsidian");

        let light = ThemePreset::default_light();
        assert!(validate_theme_preset(&light).is_ok());
    }

    #[test]
    fn low_contrast_theme_is_rejected() {
        let mut bad = ThemePreset::default_dark();
        bad.text_primary = "#1e293b".into(); // dark gray text on dark navy background
        let err = validate_theme_preset(&bad).unwrap_err();
        assert!(err.contains("WCAG AA"));
    }
}
