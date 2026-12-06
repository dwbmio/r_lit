//! Explicit Google Play Console manual web-UI gates (where Google Play Android Publisher
//! API v3 intentionally omits write endpoints) with direct clickable URLs and exact copy-paste guides.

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
    pub package_name: String,
    pub app_name: String,
    pub developer_id: Option<String>,
    pub app_id: Option<String>,
    pub region_mode: String,
    pub online_mode: String,
    pub target_age: String,
    pub manual_gates: Vec<ManualGate>,
    pub automated_after_manual: Vec<String>,
}

pub fn console_app_url(developer_id: Option<&str>, app_id: Option<&str>, suffix: &str) -> String {
    match (
        developer_id.map(str::trim).filter(|s| !s.is_empty()),
        app_id.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (Some(dev), Some(app)) => {
            format!("https://play.google.com/console/u/0/developers/{dev}/app/{app}/{suffix}")
        }
        (Some(dev), None) => format!("https://play.google.com/console/u/0/developers/{dev}/home"),
        _ => "https://play.google.com/console/u/0/developers".to_string(),
    }
}

pub fn build_manual_checklist(
    package_name: &str,
    app_name: &str,
    developer_id: Option<&str>,
    app_id: Option<&str>,
    region_mode: &str,
    online_mode: &str,
    target_age: &str,
) -> ManualChecklistReport {
    let dev_clean = developer_id.map(str::trim).filter(|s| !s.is_empty());
    let app_clean = app_id.map(str::trim).filter(|s| !s.is_empty());
    let home_url = match dev_clean {
        Some(d) => format!("https://play.google.com/console/u/0/developers/{d}/home"),
        None => "https://play.google.com/console/u/0/developers".into(),
    };
    let users_url = match dev_clean {
        Some(d) => {
            format!("https://play.google.com/console/u/0/developers/{d}/users-and-permissions")
        }
        None => "https://play.google.com/console/u/0/developers".into(),
    };
    let app_content_url = console_app_url(dev_clean, app_clean, "app-content/overview");
    let prod_countries_url = console_app_url(
        dev_clean,
        app_clean,
        "tracks/production?tab=countryAvailability",
    );
    let publishing_url = console_app_url(dev_clean, app_clean, "publishing");

    let is_online = online_mode.eq_ignore_ascii_case("online");
    let is_eu = matches!(region_mode, "eu_us" | "global");

    let data_safety_summary = if is_online {
        "收集数据=Yes | 传输加密=Yes (HTTPS/WSS) | 删号入口=Yes (App 内设置->账号->删除账号 + 隐私页 URL) | 勾选: App activity(App interactions)、App info & performance(Diagnostics)、Device or other IDs(仅 Collected/Analytics & App functionality，非 Shared) | 不承诺面向儿童家庭政策"
    } else {
        "纯离线且 CI 不注入 BI key：收集数据=No（若开启 BI 则必须选 Yes 并勾选 App interactions / Diagnostics / Device IDs 且传输加密=Yes）"
    };

    let target_age_value = match target_age {
        "18+" => "仅勾选 18 and over（规避 Families Policy & COPPA）",
        _ => "勾选 13–15, 16–17, 18 and over（严禁勾选 13 岁以下；不勾选 Appeal to children，规避 Families Policy & COPPA）",
    };

    let country_guidance = match region_mode {
        "us_only" => "United States（先发美区验证过审与线上联机稳定性，再按需扩展其他地区）",
        "eu_us" => "US / CA / 拉美 + EU/EEA / UK（不含中国大陆；发欧盟须确保账号 Owner 已完成交易者身份声明）",
        _ => "按目标海外市场勾选（跳过未获批区域；含欧盟时须先完成交易者身份声明）",
    };

    let gates = vec![
        ManualGate {
            id: "manual_service_account_permissions".into(),
            order: 1,
            title: "确认 GCP Service Account 已获 Play Console 应用发布权限".into(),
            required: true,
            once_per: "team_once".into(),
            why_manual: "Play Console 用户与 Service Account 权限只能由账号管理员/所有者在网页后台授予，API 无法自行提权。".into(),
            portal_url: users_url,
            steps: vec![
                "打开 Play Console -> 用户和权限，确认 Service Account（如 anubis-play@<gcp-project>.iam.gserviceaccount.com）状态为「有效」".into(),
                "确认已对当前应用授予：发布到正式版 + 发布到测试轨道 + 管理商店发布（或应用管理员）".into(),
                "在本机或 CI 配置 GP_SERVICE_ACCOUNT_PATH=<sa.json>（或 GP_IMPERSONATE_SERVICE_ACCOUNT=<sa-email> + `gcloud auth login`），运行 `gp-release auth-check --package-name ...` 验通".into(),
            ],
            prefilled_values: vec![
                ManualField { label: "包名".into(), value: package_name.into() },
                ManualField { label: "所需最小权限".into(), value: "Release to production + Release to testing tracks + Manage store presence".into() },
            ],
        },
        ManualGate {
            id: "manual_app_content_policy".into(),
            order: 2,
            title: "校准「应用内容」政策表单（目标受众 13+ / 数据安全 / 隐私政策）".into(),
            required: true,
            once_per: "policy_change".into(),
            why_manual: "Google Play Android Publisher API v3 未开放目标受众、数据安全表单、IARC 分级和隐私政策 URL 写接口，须在网页核对保存。".into(),
            portal_url: app_content_url,
            steps: vec![
                "进入「应用内容 -> 已处理 -> 目标受众群体和内容」：取消全部 13 岁以下年龄段（5岁及以下 / 6-8 / 9-12），仅保留 13–15、16–17、年满 18 岁，且 Appeal to children 选 No（消除家庭政策/COPPA 拦截）".into(),
                "进入「数据安全」：按本次真实版本口径（全球联机+BI+删号 vs 纯离线）逐项核对，确保与包内/官网隐私政策严丝合缝".into(),
                "确认隐私政策 URL 返回 HTTP 200 且正文与当前版本行为一致（联机版须写明联机数据、BI 诊断及应用内永久删号路径）".into(),
                "确认广告声明（No ads）、广告 ID（No AD_ID）与 IARC 内容分级均为最新状态".into(),
            ],
            prefilled_values: vec![
                ManualField { label: "目标受众年龄".into(), value: target_age_value.into() },
                ManualField { label: "数据安全口径".into(), value: data_safety_summary.into() },
            ],
        },
        ManualGate {
            id: "manual_production_countries".into(),
            order: 3,
            title: "在「正式版 -> 国家/地区」勾选首次发行国家/地区".into(),
            required: true,
            once_per: "app_once".into(),
            why_manual: "Play Publisher API v3 不支持直接编辑正式版轨道的国家/地区清单；首次必须手动添加国家/地区，后续发版自动沿用。".into(),
            portal_url: prod_countries_url,
            steps: vec![
                "打开「正式版 -> 国家/地区」标签页，点击「添加国家/地区」".into(),
                format!("按本次目标区域勾选：{country_guidance}"),
                "保存生效（之后每次 `gp-release upload-aab` / `submit-review` 会自动复用该国家/地区配置）".into(),
            ],
            prefilled_values: vec![
                ManualField { label: "区域模式".into(), value: region_mode.into() },
                ManualField { label: "目标国家/地区".into(), value: country_guidance.into() },
            ],
        },
        ManualGate {
            id: "manual_trader_status".into(),
            order: 4,
            title: "账号所有者（Owner）声明交易者身份（EU DSA / Play 账号合规）".into(),
            required: is_eu,
            once_per: "account_once".into(),
            why_manual: "仅开发者账号所有者（Owner，不可由普通管理员代点）可在首页完成交易者身份声明；欧盟区强阻塞，全球截止日以 Console 横幅为准（如 2027-02）。".into(),
            portal_url: home_url,
            steps: vec![
                "使用开发者账号所有者（Owner）Google 账号登录 Play Console 首页".into(),
                "点击顶部「声明您的交易者身份 -> 开始」，选择商业开发者（Trader）并完成公司名称、地址与联系邮箱核验".into(),
            ],
            prefilled_values: vec![
                ManualField { label: "适用范围".into(), value: if is_eu { "欧盟分发强必填".into() } else { "美区首发不阻塞，须在截止日期前由 Owner 完成".into() } },
            ],
        },
        ManualGate {
            id: "manual_managed_publishing_release".into(),
            order: 5,
            title: "自管式发布模式下：审核通过后点击发布上线（或关闭自管式发布）".into(),
            required: false,
            once_per: "per_release_if_managed".into(),
            why_manual: "若开启「自管式发布模式（Managed Publishing）」，Google 审核通过后更改会停在「已可发布的更改」，需人工在发布概览点最终发布。".into(),
            portal_url: publishing_url,
            steps: vec![
                "执行 `gp-release submit-review --confirm` 送审后，在「发布概览」查看审核进度".into(),
                "Google 审核通过后，进入「发布概览 -> 已可发布的更改」点击「发布更改」即可对玩家正式上线".into(),
            ],
            prefilled_values: vec![
                ManualField { label: "应用名称".into(), value: app_name.into() },
                ManualField { label: "包名".into(), value: package_name.into() },
            ],
        },
    ];

    ManualChecklistReport {
        package_name: package_name.to_string(),
        app_name: app_name.to_string(),
        developer_id: dev_clean.map(ToString::to_string),
        app_id: app_clean.map(ToString::to_string),
        region_mode: region_mode.to_string(),
        online_mode: online_mode.to_string(),
        target_age: target_age.to_string(),
        manual_gates: gates,
        automated_after_manual: vec![
            format!("gp-release auth-check --package-name {package_name}"),
            format!("gp-release verify-aab --aab <signed.aab> --package-name {package_name} --stage prod --require-plugin --require-zuma-i18n"),
            format!("gp-release inspect-app --package-name {package_name}"),
            format!("gp-release sync-metadata --package-name {package_name} --locale en-US --manifest <listing.json> --dry-run"),
            format!("gp-release sync-graphics --package-name {package_name} --locale en-US --assets-dir <store_kit_dir> --dry-run"),
            format!("gp-release upload-aab --package-name {package_name} --aab <signed.aab> --track internal --release-name 1.4.1"),
            format!("gp-release update-track --package-name {package_name} --track production --version-code <CODE> --release-name 1.4.1 --allow-production --dry-run"),
            format!("gp-release submit-review --package-name {package_name} --track production --version-code <CODE> --release-name 1.4.1 --allow-production --confirm"),
            format!("gp-release status --package-name {package_name}"),
        ],
    }
}
