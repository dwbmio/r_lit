//! Explicit Apple App Store Connect manual web-UI gates (where Apple's official REST API
//! intentionally omits endpoints) with direct clickable URLs and exact copy-paste field guides.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ManualGate {
    pub id: String,
    pub order: u8,
    pub title: String,
    pub required: bool,
    pub once_per: String,
    pub why_manual: String,
    pub portal_url: String,
    pub steps: Vec<String>,
    pub prefilled_values: Vec<ManualField>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ManualField {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ManualChecklistReport {
    pub bundle_id: String,
    pub app_name: String,
    pub sku: String,
    pub region_mode: String,
    pub app_id: Option<String>,
    pub manual_gates: Vec<ManualGate>,
    pub automated_after_manual: Vec<String>,
}

pub fn build_manual_checklist(
    bundle_id: &str,
    app_name: &str,
    sku: &str,
    app_id: Option<&str>,
    region_mode: &str,
) -> ManualChecklistReport {
    let app_id_clean = app_id.map(str::trim).filter(|s| !s.is_empty());
    let privacy_url = match app_id_clean {
        Some(aid) => format!("https://appstoreconnect.apple.com/apps/{aid}/distribution/privacy"),
        None => "https://appstoreconnect.apple.com/apps  （进入对应 App -> App Privacy）".to_string(),
    };
    let review_url = match app_id_clean {
        Some(aid) => {
            format!("https://appstoreconnect.apple.com/apps/{aid}/distribution/ios/version/inflight")
        }
        None => "https://appstoreconnect.apple.com/apps  （进入对应 App -> iOS App Version）".to_string(),
    };

    let mut gates = vec![
        ManualGate {
            id: "manual_api_key_and_agreements".into(),
            order: 1,
            title: "生成 App Store Connect API Key (.p8) 并确认协议已生效".into(),
            required: true,
            once_per: "team_once".into(),
            why_manual: "苹果要求团队 Account Holder / Admin 在网页后台一次性签发 .p8 私钥并签署最新 PLA/Paid Apps 协议，随后全部 CLI 自动化均免 Apple ID 2FA。".into(),
            portal_url: "https://appstoreconnect.apple.com/access/integrations/api".into(),
            steps: vec![
                "打开 https://appstoreconnect.apple.com/agreements 确认 Free/Paid Apps 协议状态为 Active".into(),
                "打开 https://appstoreconnect.apple.com/access/integrations/api -> Team Keys -> 点击 '+' 生成新密钥（Role 选 App Manager）".into(),
                "下载 AuthKey_<KEY_ID>.p8（仅可下载一次）放到本机受控目录，权限 chmod 600，绝不入库".into(),
                "设置本机/CI 环境变量：ASC_API_KEY_ID、ASC_API_ISSUER_ID、ASC_API_KEY_PATH，运行 `ios-release auth-check` 验证".into(),
            ],
            prefilled_values: vec![
                ManualField { label: "协议状态页".into(), value: "https://appstoreconnect.apple.com/agreements".into() },
                ManualField { label: "API Key 页面".into(), value: "https://appstoreconnect.apple.com/access/integrations/api".into() },
                ManualField { label: "推荐权限 Role".into(), value: "App Manager".into() },
            ],
        },
        ManualGate {
            id: "manual_create_app_record".into(),
            order: 2,
            title: "在 App Store Connect 网页首次新建 App 记录（建壳）".into(),
            required: app_id_clean.is_none(),
            once_per: "app_once".into(),
            why_manual: "Apple 官方公开 REST API 至今未提供 POST /v1/apps 建壳接口；必须先点 1 次新建 App，拿到 10 位数字 Apple ID 后，后续所有文案/截图/区域/提审全部可走官方 API 全自动。".into(),
            portal_url: "https://appstoreconnect.apple.com/apps".into(),
            steps: vec![
                "先运行 `ios-release ensure-bundle-id` 确保 Explicit Bundle ID 与 Sign in with Apple Capability 已就绪".into(),
                "打开 https://appstoreconnect.apple.com/apps -> 点击左上角 '+' -> New App".into(),
                "按下方预填值填完保存后，从浏览器地址栏复制 /apps/<APPLE_ID>/ 中的数字 Apple ID 回填至 titan-wall".into(),
            ],
            prefilled_values: vec![
                ManualField { label: "Platforms".into(), value: "iOS".into() },
                ManualField { label: "Name".into(), value: app_name.to_string() },
                ManualField {
                    label: "Primary Language".into(),
                    value: if region_mode == "cn_only" { "Chinese (Simplified)".into() } else { "English (U.S.)".into() },
                },
                ManualField { label: "Bundle ID".into(), value: bundle_id.to_string() },
                ManualField { label: "SKU".into(), value: sku.to_string() },
                ManualField { label: "User Access".into(), value: "Full Access".into() },
            ],
        },
        ManualGate {
            id: "manual_app_privacy_labels".into(),
            order: 3,
            title: "首次填写 App Privacy 隐私营养标签（并点击 Publish）".into(),
            required: true,
            once_per: "app_once".into(),
            why_manual: "Apple 官方公开 REST API 尚未开放 App Privacy 营养标签写入接口；首次发布只需勾 1 次并点 Publish，后续所有发版自动继承。".into(),
            portal_url: privacy_url,
            steps: vec![
                "打开上方 App Privacy 页面，确认 Privacy Policy URL 已通过 `ios-release sync-metadata` 写入".into(),
                "点击 Get Started -> 选择 Yes, we collect data from this app（若有登录/诊断）或 No（纯离线单机）".into(),
                "按与 PrivacyInfo.xcprivacy 严格一致的口径勾选：Identifiers (User ID)、User Content (Gameplay Content)、Diagnostics；全部不勾选 Tracking".into(),
                "点击右上角 Publish 发布营养标签".into(),
            ],
            prefilled_values: vec![
                ManualField { label: "Data Linked / Collected".into(), value: "User ID, Gameplay Content, Diagnostics".into() },
                ManualField { label: "Data Used to Track You".into(), value: "NONE（严禁勾选，须与 NSPrivacyTracking=false 一致）".into() },
                ManualField { label: "Version 页复核链接".into(), value: review_url },
            ],
        },
    ];

    if region_mode == "global_cn" || region_mode == "cn_only" {
        gates.push(ManualGate {
            id: "manual_china_icp_beian".into(),
            order: 4,
            title: "中国大陆区 App ICP 备案号（及含内购时的游戏版号）".into(),
            required: true,
            once_per: "app_once".into(),
            why_manual: "勾选中国大陆（China mainland）分发时，苹果要求在 App Information 填入工信部 App ICP 备案号并完成核验。".into(),
            portal_url: match app_id_clean {
                Some(aid) => format!("https://appstoreconnect.apple.com/apps/{aid}/appstore/info"),
                None => "https://appstoreconnect.apple.com/apps  （进入 App Information -> China Mainland）".into(),
            },
            steps: vec![
                "在 App Information 填入已下发的工信部 App ICP 备案号".into(),
                "若开启付费/IAP 内购，另须补交国家新闻出版署游戏版号批文".into(),
            ],
            prefilled_values: vec![
                ManualField { label: "分发区域".into(), value: region_mode.to_string() },
            ],
        });
    }

    ManualChecklistReport {
        bundle_id: bundle_id.to_string(),
        app_name: app_name.to_string(),
        sku: sku.to_string(),
        region_mode: region_mode.to_string(),
        app_id: app_id_clean.map(ToString::to_string),
        manual_gates: gates,
        automated_after_manual: vec![
            "ios-release auth-check                        # 校验 .p8 私钥与 ES256 JWT 连通性".into(),
            "ios-release ensure-bundle-id                  # 官方 API 注册 Explicit Bundle ID + 开启 SIWA 等 Capability".into(),
            "ios-release inspect-app                       # 官方 API 读取 App ID / 版本状态 / Build / 提审队列".into(),
            "ios-release sync-metadata --manifest ...      # 官方 API 同步英文(en-US)名称/副标题/简介/关键词/URL/审核备注".into(),
            "ios-release sync-screenshots --assets-dir ... # 官方 API 校验无 Alpha 尺寸并三段上传 iPhone 6.9\" + iPad 13\" 图".into(),
            "ios-release set-availability --region overseas# 官方 API 配置纯海外分发区（自动排除中国大陆 CHN）".into(),
            "ios-release upload-build --ipa ...            # 官方 API Key 免密上传 IPA 并轮询至 VALID".into(),
            "ios-release submit-review --confirm           # 官方 reviewSubmissions v1 绑定 Build 并正式提审".into(),
            "ios-release status                            # 实时查询审核状态与最新 Build".into(),
        ],
    }
}
