// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The Admin console's pages: which categories and pages exist, and the server permission area each one needs.
//! Enterprise-only pages (LDAP, SAML, compliance, groups, ...) are left out on purpose: no dead entries (spec 060, parity-matrix section 4).

pub struct Page {
    /// Stable id (also the accessible name's base).
    pub id: &'static str,
    pub title: &'static str,
    /// The permission area: the server permissions are `sysconsole_read_<area>` and `sysconsole_write_<area>`.
    pub area: &'static str,
    /// What will be here, and the bead that builds it.
    pub plan: &'static str,
    pub bead: &'static str,
}

pub struct Category {
    pub name: &'static str,
    pub pages: &'static [Page],
}

const fn p(id: &'static str, title: &'static str, area: &'static str, plan: &'static str, bead: &'static str) -> Page {
    Page { id, title, area, plan, bead }
}

pub static CATEGORIES: [Category; 9] = [
    Category {
        name: "About",
        pages: &[
            p("edition", "Edition and License", "about_edition_and_license", "The server's edition and license (view only).", "mtl-b37.2"),
            p("all_settings", "All Settings", "about_edition_and_license", "Every setting the server sends you (view only).", "mtl-b37.3"),
        ],
    },
    Category {
        name: "Reporting",
        pages: &[
            p("site_stats", "Site Statistics", "reporting_site_statistics", "Counts of users, teams, channels, posts and sessions.", "mtl-b37.2"),
            p("team_stats", "Team Statistics", "reporting_team_statistics", "The same counts for one team.", "mtl-b37.2"),
            p("workspace", "Workspace Optimization", "reporting_site_statistics", "Checks of the configuration, with suggestions.", "mtl-b37.23"),
            p("logs", "Server Logs", "reporting_server_logs", "The server log, with a level filter and download.", "mtl-b37.22"),
        ],
    },
    Category {
        name: "User Management",
        pages: &[
            p("users", "Users", "user_management_users", "Search, filter and open users; deactivate, change roles, reset passwords, remove MFA, revoke sessions.", "mtl-b37.4, mtl-b37.5"),
            p("teams", "Teams", "user_management_teams", "Teams, including archived and private ones: settings, access and members.", "mtl-b37.6"),
            p("channels", "Channels", "user_management_channels", "Channels, including archived and private ones: privacy, archive and members.", "mtl-b37.7"),
            p("permissions", "Permissions", "user_management_permissions", "The permission schemes, role by role.", "mtl-b37.8"),
            p("system_roles", "System Roles", "user_management_system_roles", "Who holds the system administrator roles.", "mtl-b37.5, mtl-b37.25"),
        ],
    },
    Category {
        name: "Environment",
        pages: &[
            p("web_server", "Web Server", "environment_web_server", "Site URL, listen address, TLS and connection settings.", "mtl-b37.11"),
            p("database", "Database", "environment_database", "Connection pool settings and database actions.", "mtl-b37.11"),
            p("file_storage", "File Storage", "environment_file_storage", "Where files are kept, and the connection test.", "mtl-b37.11"),
            p("image_proxy", "Image Proxy", "environment_image_proxy", "The image proxy settings.", "mtl-b37.11"),
            p("smtp", "SMTP", "environment_smtp", "Outgoing email settings and the test email.", "mtl-b37.11"),
            p("push", "Push Notification Server", "environment_push_notification_server", "The push notification server settings.", "mtl-b37.11"),
            p("rate_limiting", "Rate Limiting", "environment_rate_limiting", "Request rate limits.", "mtl-b37.11"),
            p("logging", "Logging", "environment_logging", "Log level and output settings.", "mtl-b37.11"),
            p("sessions", "Session Lengths", "environment_session_lengths", "How long sessions last.", "mtl-b37.11"),
            p("performance", "Performance Monitoring", "environment_performance_monitoring", "Metrics settings.", "mtl-b37.11"),
            p("developer", "Developer", "environment_developer", "Developer settings and the untrusted-connection list.", "mtl-b37.15"),
        ],
    },
    Category {
        name: "Site Configuration",
        pages: &[
            p("customization", "Customization", "site_customization", "Site name, branding and help links.", "mtl-b37.10"),
            p("localization", "Localization", "site_localization", "Default language and available languages.", "mtl-b37.10"),
            p("users_teams", "Users and Teams", "site_users_and_teams", "Limits and defaults for users and teams.", "mtl-b37.10"),
            p("notifications", "Notifications", "site_notifications", "Server notification settings.", "mtl-b37.10"),
            p("banner", "Announcement Banner", "site_announcement_banner", "The banner shown to everyone.", "mtl-b37.10"),
            p("emoji", "Emoji", "site_emoji", "Whether people may add custom emoji.", "mtl-b37.10"),
            p("posts", "Posts", "site_posts", "Post settings such as edit time and link previews.", "mtl-b37.10"),
            p("files", "File Sharing and Downloads", "site_file_sharing_and_downloads", "File upload and download settings.", "mtl-b37.10"),
            p("public_links", "Public Links", "site_public_links", "Public file links.", "mtl-b37.10"),
            p("notices", "Notices", "site_notices", "Notices from Mattermost.", "mtl-b37.10"),
        ],
    },
    Category {
        name: "Authentication",
        pages: &[
            p("signup", "Signup", "authentication_signup", "Who may create an account.", "mtl-b37.13"),
            p("email_auth", "Email", "authentication_email", "Email sign-in settings.", "mtl-b37.13"),
            p("password", "Password", "authentication_password", "Password rules.", "mtl-b37.13"),
            p("mfa", "MFA", "authentication_mfa", "Multi-factor authentication settings.", "mtl-b37.13"),
        ],
    },
    Category {
        name: "Integrations",
        pages: &[
            p("integrations", "Integration Management", "integrations_integration_management", "Integration settings.", "mtl-b37.18"),
            p("incoming_hooks", "Incoming Webhooks", "integrations_integration_management", "A team's incoming webhooks.", "mtl-b37.16"),
            p("outgoing_hooks", "Outgoing Webhooks", "integrations_integration_management", "A team's outgoing webhooks.", "mtl-b37.16"),
            p("commands", "Slash Commands", "integrations_integration_management", "A team's custom slash commands.", "mtl-b37.17"),
            p("oauth_apps", "OAuth 2.0 Applications", "integrations_integration_management", "The apps that may ask for access to accounts.", "mtl-b37.18"),
            p("bots", "Bot Accounts", "integrations_bot_accounts", "Bot accounts and their tokens.", "mtl-b37.19"),
            p("gif", "GIF", "integrations_gif", "GIF picker settings.", "mtl-b37.19"),
            p("cors", "CORS", "integrations_cors", "Cross-origin settings.", "mtl-b37.19"),
        ],
    },
    Category { name: "Plugins", pages: &[p("plugins", "Plugin Management", "plugins", "Installed plugins: status, enable, disable, remove (no per-plugin settings).", "mtl-b37.21")] },
    Category {
        name: "Experimental",
        pages: &[
            p("experimental", "Features", "experimental_features", "Experimental settings.", "mtl-b37.15"),
            p("flags", "Feature Flags", "experimental_feature_flags", "The server's feature flags (view only).", "mtl-b37.3"),
        ],
    },
];

/// All pages in menu order.
pub fn all() -> impl Iterator<Item = &'static Page> {
    CATEGORIES.iter().flat_map(|c| c.pages.iter())
}

pub fn find(id: &str) -> Option<&'static Page> {
    all().find(|p| p.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_areas_look_like_permission_names() {
        let mut seen = std::collections::HashSet::new();
        for p in all() {
            assert!(seen.insert(p.id), "duplicate page id {}", p.id);
            assert!(!p.area.is_empty() && p.area.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'), "area {}", p.area);
            assert!(p.bead.starts_with("mtl-b37."), "{} needs a bead", p.id);
        }
        assert!(CATEGORIES.len() <= 16, "admin_fold has 16 bits"); // one bit per category in Settings::admin_fold
    }
}
