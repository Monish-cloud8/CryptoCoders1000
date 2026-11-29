//! Versioned SimSlim-equivalent daemon allowlist.
//!
//! Derived from SimSlim (`https://github.com/MobAI-App/simslim`), MIT License,
//! Copyright (c) 2026 Interlap. See `THIRD_PARTY_NOTICES.md`.
//!
//! Only labels in this file may be passed to `launchctl` inside a simulator.
//! Host launchd is never a target.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const ALLOWLIST_VERSION: u32 = 1;

/// iOS 18.5 is the earliest runtime SimSlim verified as keeping disable
/// overrides across reboot. Older runtimes still accept `disable` in memory.
pub const PERSISTENT_OVERRIDE_MAJOR: u32 = 18;
pub const PERSISTENT_OVERRIDE_MINOR: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CategoryId {
    Widgets,
    Siri,
    Search,
    Icloud,
    Store,
    Pim,
    Web,
    Family,
    Health,
    Photos,
    Apps,
    Messaging,
    Connectivity,
    Telemetry,
    Other,
}

impl CategoryId {
    pub const ALL: [CategoryId; 15] = [
        Self::Widgets,
        Self::Siri,
        Self::Search,
        Self::Icloud,
        Self::Store,
        Self::Pim,
        Self::Web,
        Self::Family,
        Self::Health,
        Self::Photos,
        Self::Apps,
        Self::Messaging,
        Self::Connectivity,
        Self::Telemetry,
        Self::Other,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Widgets => "widgets",
            Self::Siri => "siri",
            Self::Search => "search",
            Self::Icloud => "icloud",
            Self::Store => "store",
            Self::Pim => "pim",
            Self::Web => "web",
            Self::Family => "family",
            Self::Health => "health",
            Self::Photos => "photos",
            Self::Apps => "apps",
            Self::Messaging => "messaging",
            Self::Connectivity => "connectivity",
            Self::Telemetry => "telemetry",
            Self::Other => "other",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        Self::ALL
            .iter()
            .copied()
            .find(|id| id.as_str() == value)
            .ok_or_else(|| format!("Unknown simulator slim category `{value}`."))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub downside: &'static str,
    pub approx_memory_mb: u32,
    pub labels: &'static [&'static str],
    pub always_enabled: &'static [AlwaysEnabled],
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlwaysEnabled {
    pub label: &'static str,
    pub reason: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Feature {
    pub id: &'static str,
    pub name: &'static str,
    pub labels: &'static [&'static str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SlimProfileKind {
    Balanced,
    MaximumSavings,
    Custom,
}

impl SlimProfileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::MaximumSavings => "maximum-savings",
            Self::Custom => "custom",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "balanced" => Ok(Self::Balanced),
            "maximum-savings" | "maximum" => Ok(Self::MaximumSavings),
            "custom" => Ok(Self::Custom),
            other => Err(format!(
                "Unknown simulator profile `{other}`. Use balanced, maximum-savings, or custom."
            )),
        }
    }
}

/// Balanced keeps the services most iOS apps need while developing: push,
/// StoreKit, universal links, Spotlight, and Contacts/Calendar/Mail.
pub const BALANCED_EXCEPT: &[&str] = &["store", "web", "pim", "search"];

pub const CATEGORIES: &[Category] = &[
    Category {
        id: "widgets",
        name: "Widgets & Wallpaper",
        description: "Home and lock screen posters, widgets, and Live Activities.",
        downside: "Home and Lock Screen widgets, wallpaper posters, and Live Activities stop updating.",
        approx_memory_mb: 675,
        labels: &[
            "com.apple.PosterBoard",
            "com.apple.chronod",
            "com.apple.liveactivitiesd",
        ],
        always_enabled: &[],
    },
    Category {
        id: "siri",
        name: "Siri & Intelligence",
        description: "Siri, Apple Intelligence, speech, and on-device ML model services.",
        downside: "Siri, speech features, and Apple Intelligence services are unavailable.",
        approx_memory_mb: 265,
        labels: &[
            "com.apple.assistantd",
            "com.apple.assistant_cdmd",
            "com.apple.assistant_service",
            "com.apple.siriactionsd",
            "com.apple.siriinferenced",
            "com.apple.siriknowledged",
            "com.apple.sirittsd",
            "com.apple.siri.context.service",
            "com.apple.siri.acousticsignature",
            "com.apple.corespeechd",
            "com.apple.voiced",
            "com.apple.voicebankingd",
            "com.apple.speechmodeltrainingd",
            "com.apple.intelligenceplatformd",
            "com.apple.intelligencecontextd",
            "com.apple.intelligenceflowd",
            "com.apple.intelligencetasksd",
            "com.apple.generativeexperiencesd",
            "com.apple.knowledgeconstructiond",
            "com.apple.naturallanguaged",
            "com.apple.textunderstandingd",
            "com.apple.modelcatalogd",
            "com.apple.modelmanagerd",
            "com.apple.mlhostd",
            "com.apple.mlruntimed",
            "com.apple.suggestd",
            "com.apple.parsecd",
            "com.apple.parsec-fbf",
            "com.apple.proactiveeventtrackerd",
        ],
        always_enabled: &[],
    },
    Category {
        id: "search",
        name: "Spotlight & Search",
        description: "On-device Spotlight and in-Settings search services.",
        downside: "Spotlight and Settings search return no results.",
        approx_memory_mb: 50,
        labels: &[
            "com.apple.searchd",
            "com.apple.searchtoold",
            "com.apple.spotlightknowledged",
            "com.apple.spotlightknowledged.updater",
            "com.apple.corespotlightservice",
        ],
        always_enabled: &[],
    },
    Category {
        id: "icloud",
        name: "iCloud & Apple Account",
        description: "iCloud sync, Apple Account, keychain, and backup services.",
        downside: "iCloud sync, Apple Account, Keychain, and backup workflows will not work.",
        approx_memory_mb: 100,
        labels: &[
            "com.apple.appleaccountd",
            "com.apple.appleaccounttransparencyd",
            "com.apple.appleidsetupd",
            "com.apple.akd",
            "com.apple.amsaccountsd",
            "com.apple.amsengagementd",
            "com.apple.amsondevicestoraged",
            "com.apple.cloudd",
            "com.apple.cloudphotod",
            "com.apple.ckdiscretionaryd",
            "com.apple.cloudsettingssyncagent",
            "com.apple.bird",
            "com.apple.syncdefaultsd",
            "com.apple.cdpd",
            "com.apple.sosd",
            "com.apple.SecureBackupDaemon",
            "com.apple.TrustedPeersHelper",
            "com.apple.protectedcloudstorage.protectedcloudkeysyncing",
            "com.apple.icloudmailagent",
            "com.apple.icloudsubscriptionoptimizerd",
            "com.apple.communicationtrustd",
        ],
        always_enabled: &[],
    },
    Category {
        id: "store",
        name: "App Store, Push & Media",
        description: "App Store, push notification, StoreKit, and media services.",
        downside: "Remote push notifications and StoreKit or App Store testing will not work.",
        approx_memory_mb: 80,
        labels: &[
            "com.apple.appstored",
            "com.apple.appstorecomponentsd",
            "com.apple.apsd",
            "com.apple.itunescloudd",
            "com.apple.itunesstored",
            "com.apple.storekitd",
            "com.apple.amsaccountsd",
            "com.apple.amsengagementd",
            "com.apple.amsondevicestoraged",
            "com.apple.passd",
            "com.apple.financed",
            "com.apple.videosubscriptionsd",
            "com.apple.assetsubscriptiond",
            "com.apple.musicd",
        ],
        always_enabled: &[],
    },
    Category {
        id: "pim",
        name: "Mail, Calendar & Contacts",
        description: "Mail, Calendar, Contacts, Reminders, and related sync services.",
        downside: "Contacts, Calendar, Reminders, and Mail-backed pickers or sync may fail.",
        approx_memory_mb: 80,
        labels: &[
            "com.apple.email.maild",
            "com.apple.exchangesyncd",
            "com.apple.dataaccess.dataaccessd",
            "com.apple.calaccessd",
            "com.apple.remindd",
            "com.apple.contactsd",
            "com.apple.contacts.postersyncd",
            "com.apple.peopled",
        ],
        always_enabled: &[],
    },
    Category {
        id: "web",
        name: "Safari Sync & Web Services",
        description: "Safari sync, web push, privacy, and universal-link services.",
        downside: "Universal links and Safari sync or background web services will not work.",
        approx_memory_mb: 50,
        labels: &[
            "com.apple.SafariBookmarksSyncAgent",
            "com.apple.Safari.History",
            "com.apple.Safari.passwordbreachd",
            "com.apple.Safari.SafeBrowsing.Service",
            "com.apple.safarifetcherd",
            "com.apple.WebBookmarks.webbookmarksd",
            "com.apple.webkit.adattributiond",
            "com.apple.webkit.webpushd",
            "com.apple.webprivacyd",
            "com.apple.swcd",
        ],
        always_enabled: &[],
    },
    Category {
        id: "family",
        name: "Family & Screen Time",
        description: "Family Sharing, Screen Time, and usage tracking.",
        downside: "Family Sharing, Screen Time, and usage tracking stop working.",
        approx_memory_mb: 65,
        labels: &[
            "com.apple.familycircled",
            "com.apple.FamilyControlsAgent",
            "com.apple.familynotification",
            "com.apple.askpermissiond",
            "com.apple.asktod",
            "com.apple.ScreenTimeAgent",
            "com.apple.ScreenTimeSettingsAgent",
            "com.apple.UsageTrackingAgent",
        ],
        always_enabled: &[],
    },
    Category {
        id: "health",
        name: "Health, Home & Fitness",
        description: "HealthKit, HomeKit, and Fitness services.",
        downside: "HealthKit, HomeKit, and Fitness integrations will not work.",
        approx_memory_mb: 135,
        labels: &[
            "com.apple.healthd",
            "com.apple.healthappd",
            "com.apple.healthcontentd",
            "com.apple.healtheventsd",
            "com.apple.healthrecordsd",
            "com.apple.finhealthd",
            "com.apple.homed",
            "com.apple.homeeventsd",
            "com.apple.fitcore",
            "com.apple.fitcore.session",
            "com.apple.fitnesscoachingd",
            "com.apple.fitnessintelligenced",
            "com.apple.activityawardsd",
            "com.apple.activitysharingd",
        ],
        always_enabled: &[],
    },
    Category {
        id: "photos",
        name: "Photos & Media Analysis",
        description: "Photos library, photo analysis, and media analysis services.",
        downside: "Photo picker, Photos-library workflows, and media analysis may fail.",
        approx_memory_mb: 60,
        labels: &[
            "com.apple.photoanalysisd",
            "com.apple.photosface",
            "com.apple.mediaanalysisd",
            "com.apple.mediaanalysisd.service",
            "com.apple.mediastream.mstreamd",
            "com.apple.medialibraryd",
            "com.apple.assetsd",
            "com.apple.assetsd.nebulad",
        ],
        always_enabled: &[],
    },
    Category {
        id: "apps",
        name: "News, Weather, Maps & Games",
        description: "News, Weather, Maps, Tips, and game services.",
        downside: "News, Weather, Maps background data, and game-controller services are unavailable.",
        approx_memory_mb: 90,
        labels: &[
            "com.apple.newsd",
            "com.apple.weatherd",
            "com.apple.Maps.mapssyncd",
            "com.apple.Maps.mapspushd",
            "com.apple.Maps.geocorrectiond",
            "com.apple.maps.destinationd",
            "com.apple.MapKit.SnapshotService",
            "com.apple.jetpackassetd",
            "com.apple.tipsd",
            "com.apple.gamed",
            "com.apple.gamesaved",
            "com.apple.GameController.gamecontrollerd",
        ],
        always_enabled: &[],
    },
    Category {
        id: "messaging",
        name: "Messaging & FaceTime",
        description: "iMessage, FaceTime, call, and identity services.",
        downside: "iMessage, FaceTime, and related identity services will not work.",
        approx_memory_mb: 60,
        labels: &[
            "com.apple.identityservicesd",
            "com.apple.ids_simd",
            "com.apple.imautomatichistorydeletionagent",
            "com.apple.imcore.imtransferagent",
            "com.apple.imdpersistence.IMDPersistenceAgent",
            "com.apple.facetimemessagestored",
            "com.apple.telephonyutilities.callservicesd",
        ],
        always_enabled: &[],
    },
    Category {
        id: "connectivity",
        name: "Sharing & Device Connectivity",
        description: "AirDrop, Continuity, CarPlay, Watch, and Find My services.",
        downside: "AirDrop, Continuity, CarPlay, Watch, and Find My connectivity will not work.",
        approx_memory_mb: 65,
        labels: &[
            "com.apple.rapportd",
            "com.apple.companiond",
            "com.apple.carkitd",
            "com.apple.wcd",
            "com.apple.tvremoted",
            "com.apple.avatarsd",
            "com.apple.stickersd",
            "com.apple.sociallayerd",
            "com.apple.announced",
            "com.apple.navd",
            "com.apple.findmy.findmylocated",
        ],
        always_enabled: &[AlwaysEnabled {
            label: "com.apple.sharingd",
            reason: "Required for system share sheets.",
        }],
    },
    Category {
        id: "telemetry",
        name: "Ads, Diagnostics & Telemetry",
        description: "DeviceCheck, ad privacy, analytics, diagnostics, and feedback services.",
        downside: "DeviceCheck plus analytics, diagnostics, and feedback services are unavailable.",
        approx_memory_mb: 105,
        labels: &[
            "com.apple.ap.adprivacyd",
            "com.apple.ap.promotedcontentd",
            "com.apple.diagnosticextensionsd",
            "com.apple.feedbackd",
            "com.apple.rtcreportingd",
            "com.apple.securityuploadd",
            "com.apple.geoanalyticsd",
            "com.apple.triald",
            "com.apple.followupd",
            "com.apple.purplebuddy.budd",
            "com.apple.devicecheckd",
        ],
        always_enabled: &[],
    },
    Category {
        id: "other",
        name: "Other Background Services",
        description: "Wallet, business services, assets, and miscellaneous background daemons.",
        downside: "Wallet, merchant, business, asset, and miscellaneous background services are unavailable.",
        approx_memory_mb: 195,
        labels: &[
            "com.apple.financed",
            "com.apple.passd",
            "com.apple.merchantd",
            "com.apple.coreidvd",
            "com.apple.businessservicesd",
            "com.apple.deviceaccessd",
            "com.apple.replicatord",
            "com.apple.linkd",
            "com.apple.ind",
            "com.apple.storagedatad",
            "com.apple.StatusKitAgent",
            "com.apple.countryd",
            "com.apple.mobileassetd",
            "com.apple.managedconfiguration.passcodenagd",
        ],
        always_enabled: &[],
    },
];

pub const FEATURES: &[Feature] = &[
    Feature {
        id: "push",
        name: "Push Notifications",
        labels: &["com.apple.apsd"],
    },
    Feature {
        id: "storekit",
        name: "StoreKit",
        labels: &[
            "com.apple.storekitd",
            "com.apple.itunesstored",
            "com.apple.amsaccountsd",
            "com.apple.amsengagementd",
            "com.apple.amsondevicestoraged",
            "com.apple.passd",
            "com.apple.financed",
        ],
    },
    Feature {
        id: "app-store",
        name: "App Store",
        labels: &["com.apple.appstored", "com.apple.itunesstored"],
    },
    Feature {
        id: "universal-links",
        name: "Universal Links",
        labels: &["com.apple.swcd"],
    },
    Feature {
        id: "spotlight",
        name: "Spotlight",
        labels: &["com.apple.searchd", "com.apple.searchtoold"],
    },
    Feature {
        id: "siri",
        name: "Siri",
        labels: &["com.apple.assistantd", "com.apple.corespeechd"],
    },
    Feature {
        id: "icloud",
        name: "iCloud",
        labels: &["com.apple.cloudd"],
    },
    Feature {
        id: "keychain-sync",
        name: "iCloud Keychain",
        labels: &["com.apple.akd"],
    },
    Feature {
        id: "contacts",
        name: "Contacts",
        labels: &["com.apple.contactsd"],
    },
    Feature {
        id: "calendar",
        name: "Calendar",
        labels: &["com.apple.calaccessd"],
    },
    Feature {
        id: "reminders",
        name: "Reminders",
        labels: &["com.apple.remindd"],
    },
    Feature {
        id: "mail",
        name: "Mail",
        labels: &["com.apple.email.maild"],
    },
    Feature {
        id: "photos",
        name: "Photos",
        labels: &["com.apple.assetsd", "com.apple.photoanalysisd"],
    },
    Feature {
        id: "health",
        name: "HealthKit",
        labels: &["com.apple.healthd"],
    },
    Feature {
        id: "homekit",
        name: "HomeKit",
        labels: &["com.apple.homed"],
    },
    Feature {
        id: "imessage",
        name: "iMessage & FaceTime",
        labels: &["com.apple.identityservicesd"],
    },
    Feature {
        id: "widgets",
        name: "Widgets",
        labels: &["com.apple.chronod", "com.apple.liveactivitiesd"],
    },
    Feature {
        id: "wallet",
        name: "Wallet",
        labels: &["com.apple.passd"],
    },
    Feature {
        id: "maps",
        name: "Maps",
        labels: &["com.apple.Maps.mapssyncd"],
    },
    Feature {
        id: "weather",
        name: "Weather",
        labels: &["com.apple.weatherd"],
    },
    Feature {
        id: "news",
        name: "News",
        labels: &["com.apple.newsd"],
    },
    Feature {
        id: "game-center",
        name: "Game Center",
        labels: &["com.apple.gamed"],
    },
    Feature {
        id: "find-my",
        name: "Find My",
        labels: &["com.apple.findmy.findmylocated"],
    },
    Feature {
        id: "screen-time",
        name: "Screen Time",
        labels: &["com.apple.ScreenTimeAgent"],
    },
];

/// Default capability checkboxes for a Custom profile. Common development
/// capabilities are on; background-only features are off.
pub const DEFAULT_CUSTOM_FEATURES: &[&str] = &["push", "universal-links", "storekit"];

pub fn slimmable_set() -> BTreeSet<&'static str> {
    let mut set = BTreeSet::new();
    for category in CATEGORIES {
        for label in category.labels {
            set.insert(*label);
        }
    }
    set
}

pub fn managed_set() -> BTreeSet<&'static str> {
    let mut set = slimmable_set();
    for category in CATEGORIES {
        for service in category.always_enabled {
            set.insert(service.label);
        }
    }
    set
}

pub fn is_slimmable_label(label: &str) -> bool {
    slimmable_set().contains(label)
}

pub fn is_managed_label(label: &str) -> bool {
    managed_set().contains(label)
}

pub fn is_always_enabled_label(label: &str) -> bool {
    CATEGORIES.iter().any(|category| {
        category
            .always_enabled
            .iter()
            .any(|service| service.label == label)
    })
}

pub fn feature_by_id(id: &str) -> Result<&'static Feature, String> {
    FEATURES
        .iter()
        .find(|feature| feature.id == id)
        .ok_or_else(|| format!("Unknown simulator capability `{id}`."))
}

pub fn category_by_id(id: &str) -> Result<&'static Category, String> {
    CATEGORIES
        .iter()
        .find(|category| category.id == id)
        .ok_or_else(|| format!("Unknown simulator slim category `{id}`."))
}

pub fn resolve_features(ids: &[String]) -> Result<Vec<&'static Feature>, String> {
    ids.iter().map(|id| feature_by_id(id)).collect()
}

/// Parse "18.5", "iOS 18.5", "26.0", or a simctl runtime id.
pub fn parse_ios_version(raw: &str) -> Option<(u32, u32)> {
    let trimmed = raw.trim();
    let after_ios = trimmed
        .strip_prefix("iOS")
        .map(str::trim)
        .unwrap_or(trimmed);
    if after_ios.contains("iOS-") {
        let i = after_ios.rfind("iOS-")?;
        let rest = &after_ios[i + 4..];
        let mut parts = rest.split('-');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next().unwrap_or("0").parse().unwrap_or(0);
        return Some((major, minor));
    }
    let mut parts = after_ios
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|part| !part.is_empty());
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().unwrap_or(0);
    Some((major, minor))
}

pub fn persistent_overrides_supported(os_version: &str) -> bool {
    match parse_ios_version(os_version) {
        Some((major, minor)) => {
            major > PERSISTENT_OVERRIDE_MAJOR
                || (major == PERSISTENT_OVERRIDE_MAJOR && minor >= PERSISTENT_OVERRIDE_MINOR)
        }
        None => false,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SlimSelection {
    pub except_categories: BTreeSet<String>,
    pub keep_labels: BTreeSet<String>,
}

impl SlimSelection {
    pub fn balanced() -> Self {
        Self {
            except_categories: BALANCED_EXCEPT.iter().map(|id| (*id).to_string()).collect(),
            keep_labels: BTreeSet::new(),
        }
    }

    pub fn maximum() -> Self {
        Self::default()
    }

    pub fn from_features(keep_feature_ids: &[String]) -> Result<Self, String> {
        let mut keep_labels = BTreeSet::new();
        for feature in resolve_features(keep_feature_ids)? {
            for label in feature.labels {
                keep_labels.insert((*label).to_string());
            }
        }
        Ok(Self {
            except_categories: BTreeSet::new(),
            keep_labels,
        })
    }

    pub fn from_kind(
        kind: SlimProfileKind,
        keep_feature_ids: &[String],
        except_categories: &[String],
        keep_labels: &[String],
    ) -> Result<Self, String> {
        match kind {
            SlimProfileKind::Balanced => Ok(Self::balanced()),
            SlimProfileKind::MaximumSavings => Ok(Self::maximum()),
            SlimProfileKind::Custom => {
                let mut selection = if keep_feature_ids.is_empty() {
                    Self::from_features(
                        &DEFAULT_CUSTOM_FEATURES
                            .iter()
                            .map(|id| (*id).to_string())
                            .collect::<Vec<_>>(),
                    )?
                } else {
                    Self::from_features(keep_feature_ids)?
                };
                for id in except_categories {
                    let _ = category_by_id(id)?;
                    selection.except_categories.insert(id.clone());
                }
                for label in keep_labels {
                    if !is_slimmable_label(label) {
                        return Err(format!(
                            "Cannot keep `{label}`: it is not on the simulator slim allowlist."
                        ));
                    }
                    selection.keep_labels.insert(label.clone());
                }
                Ok(selection)
            }
        }
    }

    /// Labels this profile wants disabled. Overlapping categories stay enabled
    /// when any excepted category lists them, matching SimSlim.
    pub fn desired_disabled(&self) -> BTreeSet<String> {
        let mut set: BTreeSet<String> = slimmable_set().into_iter().map(str::to_string).collect();
        for category in CATEGORIES {
            if self.except_categories.contains(category.id) {
                for label in category.labels {
                    set.remove(*label);
                }
            }
        }
        for label in &self.keep_labels {
            set.remove(label);
        }
        set
    }
}

pub fn delta(
    current_disabled: &BTreeSet<String>,
    desired_disabled: &BTreeSet<String>,
    managed: &BTreeSet<&str>,
) -> (Vec<String>, Vec<String>) {
    let mut to_disable = Vec::new();
    for label in desired_disabled {
        if managed.contains(label.as_str()) && !current_disabled.contains(label) {
            to_disable.push(label.clone());
        }
    }
    let mut to_enable = Vec::new();
    for label in current_disabled {
        if managed.contains(label.as_str()) && !desired_disabled.contains(label) {
            to_enable.push(label.clone());
        }
    }
    to_disable.sort();
    to_enable.sort();
    (to_disable, to_enable)
}

pub fn diagnose_features(
    features: &[&Feature],
    disabled: &BTreeSet<String>,
) -> Vec<FeatureDiagnosis> {
    features
        .iter()
        .map(|feature| {
            let down: Vec<String> = feature
                .labels
                .iter()
                .filter(|label| disabled.contains(**label))
                .map(|label| (*label).to_string())
                .collect();
            FeatureDiagnosis {
                id: feature.id.to_string(),
                name: feature.name.to_string(),
                ok: down.is_empty(),
                disabled: down,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FeatureDiagnosis {
    pub id: String,
    pub name: String,
    pub ok: bool,
    pub disabled: Vec<String>,
}

pub fn features_kept_by_selection(selection: &SlimSelection) -> BTreeMap<String, bool> {
    let disabled = selection.desired_disabled();
    FEATURES
        .iter()
        .map(|feature| {
            let ok = feature
                .labels
                .iter()
                .all(|label| !disabled.contains(*label));
            (feature.id.to_string(), ok)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_feature_label_is_slimmable() {
        for feature in FEATURES {
            for label in feature.labels {
                assert!(
                    is_slimmable_label(label),
                    "feature {} names non-slimmable {label}",
                    feature.id
                );
            }
        }
    }

    #[test]
    fn sharingd_is_never_slimmable() {
        assert!(!is_slimmable_label("com.apple.sharingd"));
        assert!(is_managed_label("com.apple.sharingd"));
        assert!(is_always_enabled_label("com.apple.sharingd"));
    }

    #[test]
    fn unknown_category_is_rejected() {
        assert!(category_by_id("springboard").is_err());
        assert!(CategoryId::parse("host-launchd").is_err());
    }

    #[test]
    fn unknown_feature_is_rejected() {
        assert!(feature_by_id("root").is_err());
        assert!(resolve_features(&["push".into(), "not-a-thing".into()]).is_err());
    }

    #[test]
    fn persistent_overrides_detect_runtime() {
        assert!(persistent_overrides_supported("18.5"));
        assert!(persistent_overrides_supported("iOS 26.5"));
        assert!(persistent_overrides_supported(
            "com.apple.CoreSimulator.SimRuntime.iOS-18-5"
        ));
        assert!(!persistent_overrides_supported("18.3"));
        assert!(!persistent_overrides_supported("17.5"));
        assert!(!persistent_overrides_supported("not-a-version"));
    }

    #[test]
    fn balanced_keeps_common_dev_features() {
        let selection = SlimSelection::balanced();
        let kept = features_kept_by_selection(&selection);
        assert_eq!(kept.get("push"), Some(&true));
        assert_eq!(kept.get("storekit"), Some(&true));
        assert_eq!(kept.get("universal-links"), Some(&true));
        assert_eq!(kept.get("spotlight"), Some(&true));
        assert_eq!(kept.get("contacts"), Some(&true));
        assert_eq!(kept.get("siri"), Some(&false));
        assert_eq!(kept.get("health"), Some(&false));
    }

    #[test]
    fn maximum_disables_push() {
        let selection = SlimSelection::maximum();
        let kept = features_kept_by_selection(&selection);
        assert_eq!(kept.get("push"), Some(&false));
        assert_eq!(kept.get("storekit"), Some(&false));
        assert_eq!(kept.get("photos"), Some(&false));
    }

    #[test]
    fn custom_keep_unknown_label_rejected() {
        let err = SlimSelection::from_kind(
            SlimProfileKind::Custom,
            &[],
            &[],
            &["com.apple.SpringBoard".into()],
        )
        .unwrap_err();
        assert!(err.contains("allowlist"));
    }

    #[test]
    fn delta_only_touches_managed_labels() {
        let managed = managed_set();
        let current = BTreeSet::from(["com.apple.apsd".into(), "com.unmanaged.evil".into()]);
        let desired = BTreeSet::from(["com.apple.assistantd".into()]);
        let (disable, enable) = delta(&current, &desired, &managed);
        assert_eq!(disable, vec!["com.apple.assistantd".to_string()]);
        assert_eq!(enable, vec!["com.apple.apsd".to_string()]);
        assert!(!enable.iter().any(|label| label == "com.unmanaged.evil"));
    }
}
