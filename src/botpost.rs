// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Bot and webhook posts: the `props` that mark them and may replace the name and picture. Everything here is another party's text.
//! The server strips the override props from posts people write on it (federated posts are exempt), so an override is never shown without
//! the BOT tag.

use crate::priority::Caps;
use crate::settings::pal;
use eframe::egui::{self, RichText};
use serde_json::Value;

/// Longest override name shown (characters).
const NAME_MAX: usize = 40;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BotProps {
    /// `props.from_webhook`: the only posts whose name and picture may be replaced.
    pub webhook: bool,
    /// Tagged BOT: a webhook post, or one the server marked as written by a bot account (`props.from_bot`).
    pub bot: bool,
    name: Option<String>,
    /// A plain web address (see `embeds::web`).
    icon: Option<String>,
    /// The webhook asked for its owner's own picture.
    use_user_icon: bool,
}

impl BotProps {
    pub fn from_json(props: &Value) -> BotProps {
        let yes = |k: &str| props[k].as_str() == Some("true") || props[k].as_bool() == Some(true);
        let webhook = yes("from_webhook");
        // runs of any Unicode space become one (padding cannot push things off screen); bounded first, so a huge name costs nothing
        let squeeze = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let name = props["override_username"].as_str().map(|s| squeeze(&crate::clean_to(&squeeze(&s.chars().take(NAME_MAX * 25).collect::<String>()), NAME_MAX)));
        BotProps {
            webhook,
            bot: webhook || yes("from_bot"),
            name: name.filter(|n| !n.is_empty()),
            icon: props["override_icon_url"].as_str().and_then(crate::embeds::web),
            use_user_icon: props["use_user_icon"].as_str().is_some_and(|s| !s.is_empty()) || props["use_user_icon"].as_bool() == Some(true),
        }
    }

    /// The name to show instead of the account's, when the server allows overrides.
    pub fn name(&self, caps: &Caps) -> Option<&str> {
        self.name.as_deref().filter(|_| self.webhook && caps.override_name)
    }

    /// `Some` when the account's picture must not be shown: the override picture's address, or `Some(None)` for none usable.
    pub fn icon(&self, caps: &Caps) -> Option<Option<&str>> {
        (self.webhook && caps.override_icon && !self.use_user_icon).then_some(self.icon.as_deref())
    }
}

/// The small BOT tag beside a name. No taller than the name line, so row heights do not change.
pub fn tag(ui: &mut egui::Ui) {
    ui.label(RichText::new(" BOT ").size(10.0).strong().color(pal().muted).background_color(pal().panel));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn on() -> Caps {
        Caps { override_name: true, override_icon: true, ..Default::default() }
    }

    #[test]
    fn only_webhook_posts_are_overridden_and_only_when_the_server_allows_it() {
        let p = BotProps::from_json(&json!({"from_webhook": "true", "override_username": " Deploys\u{202e}\n ", "override_icon_url": "https://x.example/i.png"}));
        assert!(p.bot && p.webhook);
        assert_eq!(p.name(&on()), Some("Deploys"));
        assert_eq!(p.icon(&on()), Some(Some("https://x.example/i.png")));
        assert_eq!((p.name(&Caps::default()), p.icon(&Caps::default())), (None, None));
        let forged = BotProps::from_json(&json!({"override_username": "admin", "override_icon_url": "https://x.example/i.png"}));
        assert_eq!((forged.bot, forged.name(&on()), forged.icon(&on())), (false, None, None));
        let bot = BotProps::from_json(&json!({"from_bot": "true", "override_username": "admin"}));
        assert!(bot.bot && !bot.webhook && bot.name(&on()).is_none());
    }

    #[test]
    fn space_padding_in_a_name_is_collapsed() {
        let p = BotProps::from_json(&json!({"from_webhook": "true", "override_username": format!("\u{3000}\u{a0} a \u{200b} \u{2003}\n\t{}b", "\u{3000}".repeat(200))}));
        assert_eq!(p.name(&on()), Some("a b"));
    }

    #[test]
    fn hostile_props_are_cleaned_capped_or_dropped() {
        for v in [json!(null), json!("x"), json!([1]), json!({"from_webhook": 1, "override_username": 7, "override_icon_url": {}})] {
            assert_eq!(BotProps::from_json(&v), BotProps::default(), "{v}");
        }
        let long = BotProps::from_json(&json!({"from_webhook": "true", "override_username": "a".repeat(100_000)}));
        assert!(long.name(&on()).unwrap().chars().count() <= NAME_MAX + 1);
        assert_eq!(BotProps::from_json(&json!({"from_webhook": "true", "override_username": "\u{200b}\u{202e} "})).name(&on()), None);
        for url in ["javascript:alert(1)", "file:///etc/passwd", "/plugins/x.png", "https://u:p@x.example/i.png", ""] {
            let p = BotProps::from_json(&json!({"from_webhook": "true", "override_icon_url": url}));
            assert_eq!(p.icon(&on()), Some(None), "{url}");
        }
        assert_eq!(BotProps::from_json(&json!({"from_webhook": "true", "use_user_icon": "true"})).icon(&on()), None);
    }
}
