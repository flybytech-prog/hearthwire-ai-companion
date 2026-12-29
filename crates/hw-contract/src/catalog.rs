//! The provider catalog: the single source (plan §2.4). `ProviderCatalog.js` is checked
//! against `hearthwire --catalog` (crates/hearthwire/tests/catalog_sync.rs); the 1.x
//! `core/catalog.py` holds the same data until 046.

use serde::{Deserialize, Serialize};

/// A catalog provider id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    Claude,
    Codex,
    Cursor,
    Antigravity,
    Copilot,
    Devin,
    Grok,
}

impl ProviderId {
    /// Every provider, in catalog order.
    pub const ALL: [Self; 7] = [
        Self::Claude,
        Self::Codex,
        Self::Cursor,
        Self::Antigravity,
        Self::Copilot,
        Self::Devin,
        Self::Grok,
    ];

    /// The id as printed.
    pub fn as_str(self) -> &'static str {
        self.entry().id
    }

    /// The id for a printed name, if it is a catalog id.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == text)
    }

    /// This provider's catalog entry.
    pub fn entry(self) -> &'static Provider {
        &CATALOG[self as usize]
    }
}

/// A metric id (a window or a billing figure).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricId {
    Session,
    Weekly,
    Daily,
    Sonnet,
    Fable,
    Spark,
    SparkWeekly,
    TotalUsage,
    AutoUsage,
    ApiUsage,
    Chat,
    Completions,
    ClaudePool,
    ClaudePoolWeekly,
    ExtraUsage,
    Credits,
}

/// v3 window `kind` (plan §2.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    Session,
    Daily,
    Weekly,
    Monthly,
    Scoped,
}

/// A metric's descriptor.
#[derive(Debug)]
pub struct Metric {
    pub id: MetricId,
    pub name: &'static str,
    pub title: &'static str,
    pub short_label: &'static str,
    /// v3 window kind and scope (model name) when the metric is a usage window. The
    /// billing-only metric `extra_usage` has none; `credits` is a Copilot window
    /// (premium requests, monthly) and Codex's billing figure (never a Codex window: the
    /// v3 rule `codex credits window`).
    pub window: Option<(WindowKind, Option<&'static str>)>,
}

const fn metric(
    id: MetricId,
    name: &'static str,
    title: &'static str,
    short_label: &'static str,
    window: Option<(WindowKind, Option<&'static str>)>,
) -> Metric {
    Metric {
        id,
        name,
        title,
        short_label,
        window,
    }
}

use WindowKind::{Daily, Monthly, Scoped, Session, Weekly};

/// Every metric, in MetricId order.
pub static METRICS: [Metric; 16] = [
    metric(
        MetricId::Session,
        "session",
        "Session",
        "S",
        Some((Session, None)),
    ),
    metric(
        MetricId::Weekly,
        "weekly",
        "Weekly",
        "W",
        Some((Weekly, None)),
    ),
    metric(MetricId::Daily, "daily", "Daily", "D", Some((Daily, None))),
    metric(
        MetricId::Sonnet,
        "sonnet",
        "Sonnet",
        "So",
        Some((Scoped, Some("Sonnet"))),
    ),
    metric(
        MetricId::Fable,
        "fable",
        "Fable",
        "F",
        Some((Scoped, Some("Fable"))),
    ),
    metric(
        MetricId::Spark,
        "spark",
        "Spark",
        "Sp",
        Some((Scoped, Some("Spark"))),
    ),
    metric(
        MetricId::SparkWeekly,
        "spark_weekly",
        "Spark Weekly",
        "SpW",
        Some((Scoped, Some("Spark"))),
    ),
    metric(
        MetricId::TotalUsage,
        "total_usage",
        "Total Usage",
        "T",
        Some((Monthly, None)),
    ),
    metric(
        MetricId::AutoUsage,
        "auto_usage",
        "Auto Usage",
        "A",
        Some((Monthly, None)),
    ),
    metric(
        MetricId::ApiUsage,
        "api_usage",
        "API Usage",
        "API",
        Some((Monthly, None)),
    ),
    metric(MetricId::Chat, "chat", "Chat", "Ch", Some((Monthly, None))),
    metric(
        MetricId::Completions,
        "completions",
        "Completions",
        "Co",
        Some((Monthly, None)),
    ),
    metric(
        MetricId::ClaudePool,
        "claude_pool",
        "Claude",
        "Cl",
        Some((Scoped, Some("Claude"))),
    ),
    metric(
        MetricId::ClaudePoolWeekly,
        "claude_pool_weekly",
        "Claude Weekly",
        "ClW",
        Some((Scoped, Some("Claude"))),
    ),
    metric(
        MetricId::ExtraUsage,
        "extra_usage",
        "Extra Usage",
        "E",
        None,
    ),
    metric(
        MetricId::Credits,
        "credits",
        "Credits",
        "C",
        Some((Monthly, None)),
    ),
];

impl MetricId {
    /// The descriptor.
    pub fn metric(self) -> &'static Metric {
        &METRICS[self as usize]
    }

    /// The id as printed.
    pub fn as_str(self) -> &'static str {
        self.metric().name
    }
}

/// A catalog entry (the fields of v2 `catalog[]`, plan §2.4 and core/catalog.py).
#[derive(Debug)]
pub struct Provider {
    pub provider: ProviderId,
    pub id: &'static str,
    pub display_name: &'static str,
    pub icon: &'static str,
    pub executable_names: &'static [&'static str],
    pub installation_indicators: &'static [&'static str],
    pub default_metric: MetricId,
    pub color: &'static str,
    pub metrics: &'static [MetricId],
}

impl Provider {
    /// Whether `metric` is one of this provider's metrics.
    pub fn has_metric(&self, metric: MetricId) -> bool {
        self.metrics.contains(&metric)
    }
}

use MetricId as M;

/// The seven providers, in catalog order (ProviderId order).
pub static CATALOG: [Provider; 7] = [
    Provider {
        provider: ProviderId::Claude,
        id: "claude",
        display_name: "Claude Code",
        icon: "provider-claude.svg",
        executable_names: &["claude"],
        installation_indicators: &["~/.claude", "~/.config/claude"],
        default_metric: M::Weekly,
        color: "#d97757",
        metrics: &[M::Session, M::Weekly, M::Sonnet, M::Fable, M::ExtraUsage],
    },
    Provider {
        provider: ProviderId::Codex,
        id: "codex",
        display_name: "Codex",
        icon: "provider-codex.svg",
        executable_names: &["codex"],
        installation_indicators: &["~/.codex", "~/.config/codex"],
        default_metric: M::Weekly,
        color: "#10a37f",
        metrics: &[M::Session, M::Weekly, M::Spark, M::SparkWeekly, M::Credits],
    },
    Provider {
        provider: ProviderId::Cursor,
        id: "cursor",
        display_name: "Cursor",
        icon: "provider-cursor.svg",
        executable_names: &["cursor", "cursor-agent"],
        installation_indicators: &["~/.cursor", "~/.config/Cursor"],
        default_metric: M::TotalUsage,
        color: "#5b5bd6",
        metrics: &[M::TotalUsage, M::AutoUsage, M::ApiUsage],
    },
    Provider {
        provider: ProviderId::Antigravity,
        id: "antigravity",
        display_name: "Antigravity",
        icon: "provider-antigravity.svg",
        executable_names: &["antigravity", "agy", "agy-ide"],
        installation_indicators: &["~/.config/Antigravity", "~/.antigravity"],
        default_metric: M::Weekly,
        color: "#4285f4",
        metrics: &[M::Session, M::Weekly, M::ClaudePool, M::ClaudePoolWeekly],
    },
    Provider {
        provider: ProviderId::Copilot,
        id: "copilot",
        display_name: "GitHub Copilot",
        icon: "provider-copilot.svg",
        executable_names: &["copilot", "github-copilot"],
        installation_indicators: &[
            "~/.config/github-copilot/apps.json",
            "~/.config/github-copilot/hosts.json",
        ],
        default_metric: M::Credits,
        color: "#8957e5",
        metrics: &[M::Credits, M::Chat, M::Completions],
    },
    Provider {
        provider: ProviderId::Devin,
        id: "devin",
        display_name: "Devin",
        icon: "provider-devin.svg",
        executable_names: &["devin"],
        installation_indicators: &["~/.local/share/devin", "~/.config/Devin"],
        default_metric: M::Weekly,
        color: "#2f81f7",
        metrics: &[M::Daily, M::Weekly],
    },
    Provider {
        provider: ProviderId::Grok,
        id: "grok",
        display_name: "Grok",
        icon: "provider-grok.svg",
        executable_names: &["grok"],
        installation_indicators: &["~/.grok"],
        default_metric: M::Weekly,
        color: "#111111",
        metrics: &[M::Weekly],
    },
];

/// v2 `catalog[].metrics[]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricEntry {
    pub id: MetricId,
    pub title: String,
    pub short_label: String,
}

/// v2 `catalog[]` (key order as core/catalog.py `as_dict`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogEntry {
    pub provider_id: ProviderId,
    pub display_name: String,
    pub icon: String,
    pub executable_names: Vec<String>,
    pub installation_indicators: Vec<String>,
    pub default_metric: MetricId,
    pub color: String,
    pub metrics: Vec<MetricEntry>,
}

/// The catalog in its v2 wire form (also the `--catalog` payload).
pub fn catalog_entries() -> Vec<CatalogEntry> {
    CATALOG
        .iter()
        .map(|p| CatalogEntry {
            provider_id: p.provider,
            display_name: p.display_name.to_owned(),
            icon: p.icon.to_owned(),
            executable_names: p.executable_names.iter().map(|s| (*s).to_owned()).collect(),
            installation_indicators: p
                .installation_indicators
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            default_metric: p.default_metric,
            color: p.color.to_owned(),
            metrics: p
                .metrics
                .iter()
                .map(|m| MetricEntry {
                    id: *m,
                    title: m.metric().title.to_owned(),
                    short_label: m.metric().short_label.to_owned(),
                })
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{CATALOG, METRICS, MetricId, ProviderId};

    #[test]
    fn tables_are_indexed_by_their_enums() {
        for (i, p) in CATALOG.iter().enumerate() {
            assert_eq!(p.provider as usize, i);
            assert_eq!(ProviderId::parse(p.id), Some(p.provider));
            assert_eq!(p.icon, format!("provider-{}.svg", p.id));
            assert!(p.has_metric(p.default_metric), "{}", p.id);
        }
        for (i, m) in METRICS.iter().enumerate() {
            assert_eq!(m.id as usize, i);
            let printed = serde_json::to_string(&m.id).unwrap();
            assert_eq!(printed, format!("\"{}\"", m.name));
        }
        assert_eq!(ProviderId::parse("Claude"), None);
        assert_eq!(MetricId::ExtraUsage.metric().window, None);
    }
}
