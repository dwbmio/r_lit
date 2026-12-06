use crate::platform::WasmPlatform;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ManualStep {
    pub id: String,
    pub title: String,
    pub frequency: String,
    pub required: bool,
    pub why_manual: String,
    pub portal_url: String,
    pub action_steps: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AutomatedStep {
    pub command: String,
    pub purpose: String,
    pub official_backing: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ManualChecklistReport {
    pub platform: WasmPlatform,
    pub platform_label: String,
    pub channel_code: String,
    pub bridge_architecture: String,
    pub appid: String,
    pub app_name: String,
    pub app_version: String,
    pub manual_gates: Vec<ManualStep>,
    pub automated_pipeline: Vec<AutomatedStep>,
}

pub fn build_manual_checklist(
    platform: WasmPlatform,
    appid: &str,
    app_name: &str,
    app_version: &str,
) -> ManualChecklistReport {
    let clean_appid = if appid.trim().is_empty() {
        match platform {
            WasmPlatform::Wx => "<your-wx-appid>",
            WasmPlatform::Dy => "<your-tt-appid>",
            WasmPlatform::Tiktok => "<your-tiktok-appid>",
        }
    } else {
        appid.trim()
    };
    let clean_name = if app_name.trim().is_empty() {
        "Anubis Chain / 阿努比斯之链"
    } else {
        app_name.trim()
    };

    let (manual_gates, automated_pipeline) = match platform {
        WasmPlatform::Wx => (
            vec![
                ManualStep {
                    id: "wx_ci_key_and_ip".into(),
                    title: "1) 配置微信代码上传密钥（private.<appid>.key）与 IP 白名单".into(),
                    frequency: "首次一次性".into(),
                    required: true,
                    why_manual: "微信公众平台需管理员扫码确认下载代码上传密钥，并登记 CI/本机出口 IP 白名单。".into(),
                    portal_url: "https://mp.weixin.qq.com/".into(),
                    action_steps: vec![
                        "登录 mp.weixin.qq.com → 开发 → 开发管理 → 开发设置 → 小程序代码上传".into(),
                        format!("管理员扫码生成并下载 private.{clean_appid}.key（严禁入库），配置环境变量 WX_PRIVATE_KEY_PATH"),
                        "将当前打包机公网 IP 加入上传 IP 白名单（或按需关闭 IP 限制）".into(),
                    ],
                },
                ManualStep {
                    id: "wx_filing_and_domains".into(),
                    title: "2) 核对微信小游戏备案 / 软著自审材料与服务器合法域名".into(),
                    frequency: "首次 / 域名变更时".into(),
                    required: true,
                    why_manual: "小游戏软著、ICP 备案与 12 张不重样实机玩法截图需在 MP 后台绑定主体提交。".into(),
                    portal_url: "https://mp.weixin.qq.com/".into(),
                    action_steps: vec![
                        "开发设置 → 服务器域名：登记 https://gamesci-lite.online / https://r2.gamesci-lite.com / wss://gamesci-lite.online".into(),
                        "确认合规材料（软著、ICP 备案、自审报告、12 张不重样实机图）与隐私政策 https://www.gamesci-lite.com/privacy/zuma-wx/zh/ 已配置".into(),
                    ],
                },
                ManualStep {
                    id: "wx_version_audit_release".into(),
                    title: "3) 版本管理：将开发版设为体验版、提交审核并在过审后点击发布".into(),
                    frequency: "每次发版".into(),
                    required: true,
                    why_manual: "自研小游戏未接入第三方代开发平台时，微信官方未对自研号开放 submit_audit/release OpenAPI，须在 MP 网页端点击确认。".into(),
                    portal_url: "https://mp.weixin.qq.com/".into(),
                    action_steps: vec![
                        format!("先执行 `wasm-release upload --platform wx --appid {clean_appid} --app-version {app_version} --confirm` 上传开发版"),
                        "打开 mp.weixin.qq.com → 管理 → 版本管理 → 开发版本，设为体验版完成真机回归后点击「提交审核」".into(),
                        "审核通过后点击「发布」全量上线".into(),
                    ],
                },
            ],
            vec![
                AutomatedStep {
                    command: "wasm-debugger verify-package --platform wx --pkg-dir <wx-dir> --game zuma --prod".into(),
                    purpose: "纯 Rust 静态守门：校验 wx-lib JS Bridge 壳、4MB/30MB 包体、iOSHighPerformance、WASM 标记与热更 manifest".into(),
                    official_backing: "wasm-debugger (rlit_cli v1)".into(),
                },
                AutomatedStep {
                    command: "wasm-release verify-release --platform wx --project-dir <wx-dir> --screenshots-dir <12shots>".into(),
                    purpose: "校验发版前 4MB/30MB 门禁 + 12 张实机图全局 SHA-256 去重与体积范围".into(),
                    official_backing: "wasm-release (纯 Rust 离线强门禁)".into(),
                },
                AutomatedStep {
                    command: format!("wasm-release preview --platform wx --appid {clean_appid} --project-dir <wx-dir> --qr-output /tmp/wx_preview.png"),
                    purpose: "调用官方 miniprogram-ci / 微信开发者工具 CLI 生成真机预览二维码".into(),
                    official_backing: "Official miniprogram-ci / WeChat DevTools CLI".into(),
                },
                AutomatedStep {
                    command: format!("wasm-release upload --platform wx --appid {clean_appid} --project-dir <wx-dir> --app-version {app_version} --desc 'Release' --confirm"),
                    purpose: "调用官方 miniprogram-ci / WeChat DevTools CLI 自动上传开发版".into(),
                    official_backing: "Official miniprogram-ci / WeChat DevTools CLI".into(),
                },
            ],
        ),
        WasmPlatform::Dy => (
            vec![
                ManualStep {
                    id: "dy_cli_login_and_appid".into(),
                    title: "1) 抖音开发者工具 / tma-cli 扫码登录与 AppID 权限确认".into(),
                    frequency: "首次 / Token 过期时".into(),
                    required: true,
                    why_manual: "抖音开放平台 tma CLI / 抖音开发者工具需开发者账号扫码鉴权（`tma login-e` 或工具登录），密钥不入库。".into(),
                    portal_url: "https://developer.open-douyin.com/".into(),
                    action_steps: vec![
                        "登录 developer.open-douyin.com → 控制台 → 小游戏 → 核对 AppID（如 tta3e3d55e3d987cc802）与开发者成员权限".into(),
                        "本机安装 `npm i -g tt-minigame-ide-cli` 或抖音开发者工具（bytedanceide.app），执行一次登录授权".into(),
                    ],
                },
                ManualStep {
                    id: "dy_sidebar_and_filing".into(),
                    title: "2) 配置抖音侧边栏复访激励、合法域名、软著/ICP 备案与自审报告".into(),
                    frequency: "首次 / 资质变更时".into(),
                    required: true,
                    why_manual: "抖音小游戏审核强校验「首页侧边栏复访入口」（tt.navigateToScene）与 ICP/软著/合规资质，须在开放平台后台提交审核。".into(),
                    portal_url: "https://developer.open-douyin.com/".into(),
                    action_steps: vec![
                        "开发 → 开发配置 → 服务器域名：登记 https://gamesci-lite.online / https://r2.gamesci-lite.com / wss://gamesci-lite.online".into(),
                        "确认 dy-lib 已桥接侧边栏复访（tt.checkScene / tt.navigateToScene）与录屏分享（tt.getGameRecorderManager）能力（WASM 无传统二进制 SDK，全走 JS Bridge）".into(),
                        "上传软著、ICP 备案与小游戏自审报告".into(),
                    ],
                },
                ManualStep {
                    id: "dy_version_audit_release".into(),
                    title: "3) 抖音开放平台版本管理：提交审核并发布上线".into(),
                    frequency: "每次发版".into(),
                    required: true,
                    why_manual: "通过 tma / 抖音开发者工具 CLI 上传测试版后，提交审核与全量发布需在抖音开放平台后台确认版本说明与流量配置。".into(),
                    portal_url: "https://developer.open-douyin.com/".into(),
                    action_steps: vec![
                        format!("先执行 `wasm-release upload --platform dy --appid {clean_appid} --project-dir <dy-dir> --app-version {app_version} --confirm` 上传测试版"),
                        "登录 developer.open-douyin.com → 小游戏管理 → 版本管理 → 测试版本 → 点击「提交审核」".into(),
                        "审核通过后点击「发布」上线".into(),
                    ],
                },
            ],
            vec![
                AutomatedStep {
                    command: "wasm-debugger verify-package --platform dy --pkg-dir <dy-dir> --game zuma --prod".into(),
                    purpose: "纯 Rust 静态守门：校验 dy-lib JS Bridge 壳、4MB/30MB 包体、enableIOSHighPerformanceModePlus 与共享 godot.wasm.br".into(),
                    official_backing: "wasm-debugger (rlit_cli v1)".into(),
                },
                AutomatedStep {
                    command: "wasm-release verify-release --platform dy --project-dir <dy-dir>".into(),
                    purpose: "发版前强门禁：4MB 主包 / 30MB 总包 + dy-lib 壳与 game.json subPackages 一致性".into(),
                    official_backing: "wasm-release (纯 Rust 离线强门禁)".into(),
                },
                AutomatedStep {
                    command: format!("wasm-release preview --platform dy --appid {clean_appid} --project-dir <dy-dir>"),
                    purpose: "调用抖音官方 tma / 抖音开发者工具 CLI 生成抖音真机扫码预览二维码".into(),
                    official_backing: "Official Douyin Mini-Game CLI (tma / bytedanceide)".into(),
                },
                AutomatedStep {
                    command: format!("wasm-release upload --platform dy --appid {clean_appid} --project-dir <dy-dir> --app-version {app_version} --desc 'Release' --confirm"),
                    purpose: "调用抖音官方 CLI 上传小游戏测试版到开放平台".into(),
                    official_backing: "Official Douyin Mini-Game CLI (tma / bytedanceide)".into(),
                },
            ],
        ),
        WasmPlatform::Tiktok => (
            vec![
                ManualStep {
                    id: "tiktok_partner_portal".into(),
                    title: "1) TikTok Mini Games Partner Portal 资质准入与版本提审".into(),
                    frequency: "首次 / 每次发版".into(),
                    required: true,
                    why_manual: "海外 TikTok Mini Games 需在官方 Partner Portal 申请入驻并提交合规与地区分级问卷。".into(),
                    portal_url: "https://developers.tiktok.com/".into(),
                    action_steps: vec![
                        "登录 developers.tiktok.com 确认 Mini Games 合作资质与 AppID".into(),
                        "核对海外英文隐私政策 https://www.gamesci-lite.com/privacy/zuma/ 与支持网址 https://www.gamesci-lite.com/en/about/#contact".into(),
                        "上传构建包并在 Partner Portal 提交过审发布".into(),
                    ],
                },
            ],
            vec![
                AutomatedStep {
                    command: "wasm-debugger verify-package --platform tiktok --pkg-dir <tt-dir> --game zuma --prod".into(),
                    purpose: "纯 Rust 静态守门：校验 TikTok WASM 包体、JS Bridge 与性能开关".into(),
                    official_backing: "wasm-debugger (rlit_cli v1)".into(),
                },
                AutomatedStep {
                    command: "wasm-release verify-release --platform tiktok --project-dir <tt-dir>".into(),
                    purpose: "发版前包体与壳文件强校验".into(),
                    official_backing: "wasm-release (纯 Rust 离线强门禁)".into(),
                },
            ],
        ),
    };

    ManualChecklistReport {
        platform,
        platform_label: platform.label().into(),
        channel_code: platform.channel_code().into(),
        bridge_architecture: platform.bridge_note().into(),
        appid: clean_appid.into(),
        app_name: clean_name.into(),
        app_version: app_version.into(),
        manual_gates,
        automated_pipeline,
    }
}
