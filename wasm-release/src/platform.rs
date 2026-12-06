use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::path::Path;

/// Supported WASM Mini-Game platforms.
/// Note: Godot WASM Mini-Games have NO binary SDKs — each platform is a pure JS capability bridge & adapter layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WasmPlatform {
    Wx,
    Dy,
    Tiktok,
}

impl WasmPlatform {
    pub fn parse_or_detect(raw: &str, project_dir: Option<&Path>, appid: Option<&str>) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "wx" | "wechat" | "wx_minigame" => return Self::Wx,
            "dy" | "douyin" | "dy_minigame" => return Self::Dy,
            "tiktok" | "tt" | "tiktok_minigame" => return Self::Tiktok,
            _ => {}
        }
        if let Some(id) = appid {
            let clean = id.trim();
            if clean.starts_with("tt") {
                return Self::Dy;
            }
            if clean.starts_with("wx") {
                return Self::Wx;
            }
        }
        if let Some(dir) = project_dir {
            if dir.join("godot-dy-shim.js").exists() || dir.join("js/douyin-adapter-godot.js").exists() {
                return Self::Dy;
            }
            if dir.join("godot-wx-shim.js").exists() || dir.join("js/wechat-adapter-godot.js").exists() {
                return Self::Wx;
            }
            if let Ok(raw_cfg) = fs::read_to_string(dir.join("project.config.json"))
                && let Ok(v) = serde_json::from_str::<Value>(&raw_cfg)
                && let Some(id) = v.get("appid").and_then(Value::as_str)
            {
                if id.starts_with("tt") {
                    return Self::Dy;
                }
                if id.starts_with("wx") {
                    return Self::Wx;
                }
            }
        }
        Self::Wx
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Wx => "wx",
            Self::Dy => "dy",
            Self::Tiktok => "tiktok",
        }
    }

    pub fn channel_code(self) -> &'static str {
        match self {
            Self::Wx => "wx_minigame",
            Self::Dy => "dy_minigame",
            Self::Tiktok => "tiktok_minigame",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Wx => "微信小游戏 (wx_minigame)",
            Self::Dy => "抖音小游戏 (dy_minigame)",
            Self::Tiktok => "TikTok Mini Games (tiktok_minigame)",
        }
    }

    pub fn portal_url(self) -> &'static str {
        match self {
            Self::Wx => "https://mp.weixin.qq.com/",
            Self::Dy => "https://developer.open-douyin.com/",
            Self::Tiktok => "https://developers.tiktok.com/",
        }
    }

    pub fn bridge_note(self) -> &'static str {
        match self {
            Self::Wx => "WASM 无传统二进制 SDK：纯 JS 宿主能力桥接（wx-lib -> wx.* / WXWebAssembly）",
            Self::Dy => "WASM 无传统二进制 SDK：纯 JS 宿主能力桥接（dy-lib -> tt.* / 标准 WebAssembly + .br，与微信复用同份 godot.wasm，扩展抖音侧边栏复访与录屏能力）",
            Self::Tiktok => "WASM 无传统二进制 SDK：纯 JS 宿主能力桥接（TikTok Mini Games JS Bridge -> tt.* / WebAssembly）",
        }
    }

    pub fn required_shell_files(self) -> &'static [&'static str] {
        match self {
            Self::Wx => &[
                "game.js",
                "game.json",
                "project.config.json",
                "godot-wx-shim.js",
                "js/wechat-adapter-godot.js",
                "subpkg_engine/game.js",
                "subpkg_data/game.js",
            ],
            Self::Dy => &[
                "game.js",
                "game.json",
                "project.config.json",
                "godot-dy-shim.js",
                "js/douyin-adapter-godot.js",
                "subpkg_engine/game.js",
                "subpkg_data/game.js",
            ],
            Self::Tiktok => &[
                "game.js",
                "game.json",
                "project.config.json",
                "subpkg_engine/game.js",
                "subpkg_data/game.js",
            ],
        }
    }
}
