//! Explicit WeChat MP web-UI manual handoff checklist (where official `miniprogram-ci`
//! & DevTools CLI stop at upload/preview and require MP Admin Web-UI or third-party auth).

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct WxManualField {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WxManualGate {
    pub id: String,
    pub order: u8,
    pub title: String,
    pub required: bool,
    pub once_per: String,
    pub why_manual: String,
    pub portal_url: String,
    pub mp_path: String,
    pub steps: Vec<String>,
    pub prefilled_values: Vec<WxManualField>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WxManualChecklistReport {
    pub appid: String,
    pub game_name: String,
    pub monetization: String,
    pub is_online: bool,
    pub manual_gates: Vec<WxManualGate>,
    pub automated_pipeline: Vec<String>,
}

pub fn build_wx_manual_checklist(
    appid: &str,
    game_name: &str,
    monetization: &str,
    is_online: bool,
) -> WxManualChecklistReport {
    let mut gates = vec![
        WxManualGate {
            id: "wx_manual_upload_key_and_ip".into(),
            order: 1,
            title: "生成小程序代码上传密钥（private.key）并配置 CI 出口 IP 白名单".into(),
            required: true,
            once_per: "app_once".into(),
            why_manual: "微信要求管理员扫码确认生成代码上传密钥并绑定出口 IP 白名单；配好一次后，后续 `wx-release upload` / `preview` 可无界面全自动跑通。".into(),
            portal_url: "https://mp.weixin.qq.com/".into(),
            mp_path: "微信公众平台 -> 开发管理 -> 开发设置 -> 小程序代码上传".into(),
            steps: vec![
                "登录 https://mp.weixin.qq.com/（使用对应小游戏管理员微信扫码）".into(),
                "进入「开发管理 -> 开发设置 -> 小程序代码上传」，点击生成并下载 private.<appid>.key".into(),
                "将密钥存至本机/CI 受控路径并执行 chmod 600，绝不入库；设置环境变量 WX_UPLOAD_KEY_PATH".into(),
                "在同一页面开启并添加本机/CI 出口公网 IP 至 IP 白名单（或本地开发机走微信开发者工具 CLI 登录态）".into(),
            ],
            prefilled_values: vec![
                WxManualField { label: "AppID".into(), value: appid.to_string() },
                WxManualField { label: "环境变量".into(), value: "WX_APPID / WX_UPLOAD_KEY_PATH".into() },
            ],
        },
        WxManualGate {
            id: "wx_manual_game_filing".into(),
            order: 2,
            title: "小游戏备案内容提交（1.场景 ≥3张 / 2.玩法 ≥3张 / 3.系统功能 ≥3组）".into(),
            required: true,
            once_per: "app_once".into(),
            why_manual: "小游戏备案表单与实机截图（须全局互不重样、带右上角胶囊、60KB-5MB）仅支持在微信公众平台后台提交；12 张图与全部文案已在 titan-wall `compliance::wx_minigame` 备齐，直接复制粘贴上传即可。".into(),
            portal_url: "https://mp.weixin.qq.com/".into(),
            mp_path: "微信公众平台 -> 设置 -> 小游戏备案 / 小程序备案".into(),
            steps: vec![
                "打开 titan-wall `compliance::wx_minigame` 卡片，逐项点「📋 复制」粘贴场景/玩法/系统功能文案并上传已去重的 12 张实机图".into(),
                if is_online {
                    "当前标记为联机小游戏：须先完成【小程序 ICP 备案】再提审上线".into()
                } else {
                    "纯单机 IAA 小游戏：完成【小游戏备案】即可先上线，【小程序 ICP 备案】可在后续补齐".into()
                },
            ],
            prefilled_values: vec![
                WxManualField { label: "小游戏名称".into(), value: game_name.to_string() },
                WxManualField { label: "变现模式".into(), value: monetization.to_uppercase() },
                WxManualField { label: "联网模式".into(), value: if is_online { "联机（需先完成小程序 ICP 备案）".into() } else { "纯单机 IAA（可先完成小游戏备案上线）".into() } },
            ],
        },
        WxManualGate {
            id: "wx_manual_trial_audit_release".into(),
            order: 3,
            title: "版本管理：将刚上传的开发版「选为体验版」→「提交审核」→ 过审后「发布」".into(),
            required: true,
            once_per: "each_release_unless_3rd_party".into(),
            why_manual: "微信官方 `miniprogram-ci` 与开发者工具 CLI 均不提供 `submitAudit` / `release` 接口（仅第三方开放平台服务商授权 Token 才可走 `/wxa/submit_audit`）；普通自研主体需在版本管理页点 3 下按钮完成体验版/提审/发布。".into(),
            portal_url: "https://mp.weixin.qq.com/".into(),
            mp_path: "微信公众平台 -> 管理 -> 版本管理".into(),
            steps: vec![
                "先执行 `wx-release upload` 将最新代码自动上传至「开发版本」".into(),
                "打开 https://mp.weixin.qq.com/ -> 管理 -> 版本管理，找到刚刚上传的开发版本".into(),
                "点击右侧下拉「选为体验版」供测试团队扫码验收".into(),
                "验收通过后点击「提交审核」，审核通过后再点击「全量/灰度发布」（若已接入第三方平台 WX_AUTHORIZER_TOKEN，则可直接用 `wx-release submit-audit --confirm` 与 `wx-release release --confirm` 全自动）".into(),
            ],
            prefilled_values: vec![
                WxManualField { label: "AppID".into(), value: appid.to_string() },
                WxManualField { label: "版本管理路径".into(), value: "https://mp.weixin.qq.com/ -> 管理 -> 版本管理".into() },
            ],
        },
    ];

    if monetization.eq_ignore_ascii_case("iap") || monetization.eq_ignore_ascii_case("hybrid") {
        gates.push(WxManualGate {
            id: "wx_manual_isbn_and_midas".into(),
            order: 4,
            title: "补交游戏版号批文（ISBN）并开通米大师虚拟支付".into(),
            required: true,
            once_per: "app_once".into(),
            why_manual: "含 IAP 内购的微信小游戏须在 MP 后台上传国家新闻出版署版号批文并开通虚拟支付。".into(),
            portal_url: "https://mp.weixin.qq.com/".into(),
            mp_path: "微信公众平台 -> 功能 -> 虚拟支付 / 资质提交".into(),
            steps: vec![
                "上传游戏版号核发单（ISBN）及软著证书".into(),
                "开通米大师虚拟支付并核对商品与回调配置".into(),
            ],
            prefilled_values: vec![
                WxManualField { label: "变现模式".into(), value: monetization.to_uppercase() },
            ],
        });
    }

    WxManualChecklistReport {
        appid: appid.to_string(),
        game_name: game_name.to_string(),
        monetization: monetization.to_string(),
        is_online,
        manual_gates: gates,
        automated_pipeline: vec![
            "wx-release env-check                                    # 检查微信开发者工具 CLI / miniprogram-ci / 上传密钥环境".into(),
            "wx-release verify-release --project-dir ...             # 4MB 主包 / 30MB 总包红线 + game.json + 12 张备案图唯一性守门".into(),
            "wasm-debugger verify-package --dir ...                  # 校验 Godot WASM/PCK/brotli 与引擎导出完整性".into(),
            "wx-release preview --project-dir ... --qr-out qr.png    # 自动生成真机预览二维码（支持 --dry-run）".into(),
            "wx-release upload --project-dir ... --app-version 1.0.0 # 官方 miniprogram-ci / DevTools CLI 自动上传开发版本".into(),
            "wx-release sync-domains --action get                    # 官方 OpenAPI 查询/同步服务器合法域名".into(),
            "wx-release audit-status / submit-audit / release        # 第三方平台 Token 模式下全自动提审与发布；自研模式自动输出 MP 直达指引".into(),
        ],
    }
}
