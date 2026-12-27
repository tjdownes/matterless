// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The settings pages as data (spec 060): which server settings each page shows, how each is typed and which ones can lock people out.
//! Paths, types and choices were read in the server source (`public/model/config.go`); a new setting is one line here.

pub enum Input {
    Flag,
    Int,
    Line,
    /// Several lines of one string.
    Long,
    /// A list of strings, one per line.
    List,
    /// Write-only: never shown, sent only when something is typed.
    Secret,
    /// (server value, label); a value the server has that is not listed is kept and shown as it is.
    Choice(&'static [(&'static str, &'static str)]),
    /// Shown, never changed here.
    Fixed,
}

pub struct Field {
    /// `Section.Key` in the server's configuration.
    pub path: &'static str,
    pub label: &'static str,
    pub input: Input,
    /// Why a change is dangerous; such a change also needs a typed word.
    pub risk: Option<&'static str>,
}

const fn f(path: &'static str, label: &'static str, input: Input) -> Field {
    Field { path, label, input, risk: None }
}

const fn r(path: &'static str, label: &'static str, input: Input, risk: &'static str) -> Field {
    Field { path, label, input, risk: Some(risk) }
}

use Input::{Choice, Fixed, Flag, Int, Line, List, Long, Secret};

const UNREACHABLE: &str = "A wrong value can make the server unreachable for everyone, including you.";
const SIGN_IN: &str = "This changes who can sign in. A mistake can lock people, including you, out.";
const PASSWORDS: &str = "Password rules apply when a password is next set or reset; very strict rules can block people.";
const MAIL: &str = "A wrong value stops all email from the server, including password resets and invitations.";
const STORAGE: &str = "A wrong value makes existing files unavailable.";
const LIMITS: &str = "This changes who counts against the rate limit; a wrong choice can shut everyone out at once.";
const TIMEOUT: &str = "Too short a time cuts off ordinary requests; pages then fail to load for everyone.";
const LOG_LEVELS: &[(&str, &str)] = &[("DEBUG", "Debug"), ("INFO", "Info"), ("WARN", "Warning"), ("ERROR", "Error")];
const SECURITY: &[(&str, &str)] = &[("", "None"), ("TLS", "TLS"), ("STARTTLS", "STARTTLS"), ("PLAIN", "Plain")];

// "default" is what the server sets itself; the light and dark names are its own presets
const THEMES: &[(&str, &str)] = &[("default", "Default"), ("denim", "Denim"), ("sapphire", "Sapphire"), ("quartz", "Quartz"), ("indigo", "Indigo"), ("onyx", "Onyx")];
const LIGHT_THEMES: &[(&str, &str)] = &[("", "Not set"), ("denim", "Denim"), ("sapphire", "Sapphire"), ("quartz", "Quartz")];
const DARK_THEMES: &[(&str, &str)] = &[("", "Not set"), ("indigo", "Indigo"), ("onyx", "Onyx")];

const WEB_SERVER: &[Field] = &[
    r("ServiceSettings.SiteURL", "Site URL", Line, "Links, sign-in and notifications use this address; a wrong one breaks them."),
    r("ServiceSettings.ListenAddress", "Listen address", Line, UNREACHABLE),
    r("ServiceSettings.ConnectionSecurity", "Connection security", Choice(&[("", "None"), ("TLS", "TLS")]), UNREACHABLE),
    r("ServiceSettings.TLSCertFile", "TLS certificate file (on the server)", Line, UNREACHABLE),
    r("ServiceSettings.TLSKeyFile", "TLS key file (on the server)", Line, UNREACHABLE),
    r("ServiceSettings.UseLetsEncrypt", "Use Let's Encrypt", Flag, UNREACHABLE),
    r("ServiceSettings.LetsEncryptCertificateCacheFile", "Let's Encrypt certificate cache file", Line, UNREACHABLE),
    r("ServiceSettings.Forward80To443", "Forward port 80 to 443", Flag, UNREACHABLE),
    r("ServiceSettings.ReadTimeout", "Read timeout (seconds)", Int, TIMEOUT),
    r("ServiceSettings.WriteTimeout", "Write timeout (seconds)", Int, TIMEOUT),
    r("ServiceSettings.MaximumPayloadSizeBytes", "Maximum payload size (bytes)", Int, "A small limit makes the server reject ordinary requests."),
    f("ServiceSettings.WebserverMode", "Webserver mode", Choice(&[("gzip", "gzip"), ("uncompressed", "Uncompressed"), ("disabled", "Disabled")])),
    r("ServiceSettings.EnableInsecureOutgoingConnections", "Allow insecure outgoing connections", Flag, "The server stops checking certificates on outgoing connections."),
    f("ServiceSettings.ManagedResourcePaths", "Managed resource paths", Line),
    r("ServiceSettings.MinimumDesktopAppVersion", "Minimum desktop app version (like 5.0.0, empty for any)", Line, "Desktop apps older than this version are turned away."),
];
const DATABASE: &[Field] = &[
    f("SqlSettings.DriverName", "Driver", Fixed),
    f("SqlSettings.DataSource", "Data source (set on the server)", Fixed),
    r("SqlSettings.MaxIdleConns", "Maximum idle connections", Int, "A value that is too low or high can stop the server answering."),
    r("SqlSettings.MaxOpenConns", "Maximum open connections", Int, "A value that is too low or high can stop the server answering."),
    r("SqlSettings.QueryTimeout", "Query timeout (seconds)", Int, TIMEOUT),
    r("SqlSettings.AnalyticsQueryTimeout", "Analytics query timeout (seconds)", Int, TIMEOUT),
    r("SqlSettings.ConnMaxLifetimeMilliseconds", "Maximum connection lifetime (ms)", Int, TIMEOUT),
    r("SqlSettings.ConnMaxIdleTimeMilliseconds", "Maximum connection idle time (ms)", Int, TIMEOUT),
    f("ServiceSettings.MinimumHashtagLength", "Minimum hashtag length", Int),
    f("SqlSettings.DisableDatabaseSearch", "Disable database search", Flag),
];
const FILE_STORAGE: &[Field] = &[
    r("FileSettings.DriverName", "Storage system", Choice(&[("local", "Local"), ("amazons3", "Amazon S3"), ("azureblob", "Azure Blob")]), STORAGE),
    r("FileSettings.Directory", "Local directory (on the server)", Line, STORAGE),
    f("FileSettings.MaxFileSize", "Maximum file size (bytes)", Int),
    f("FileSettings.ExtractContent", "Search inside documents", Flag),
    f("FileSettings.ExtractContentTimeout", "Content extraction timeout (seconds)", Int),
    r("FileSettings.AmazonS3Bucket", "S3 bucket", Line, STORAGE),
    r("FileSettings.AmazonS3PathPrefix", "S3 path prefix", Line, STORAGE),
    r("FileSettings.AmazonS3Region", "S3 region", Line, STORAGE),
    r("FileSettings.AmazonS3Endpoint", "S3 endpoint", Line, STORAGE),
    r("FileSettings.AmazonS3SSL", "S3 over SSL", Flag, STORAGE),
    r("FileSettings.AmazonS3AccessKeyId", "S3 access key id", Secret, STORAGE),
    r("FileSettings.AmazonS3SecretAccessKey", "S3 secret access key", Secret, STORAGE),
];
const IMAGE_PROXY: &[Field] = &[
    f("ImageProxySettings.Enable", "Enable image proxy", Flag),
    f("ImageProxySettings.ImageProxyType", "Proxy type", Choice(&[("local", "Local")])),
];
const SMTP: &[Field] = &[
    r("EmailSettings.SMTPServer", "SMTP server", Line, MAIL),
    r("EmailSettings.SMTPPort", "SMTP port", Line, MAIL),
    r("EmailSettings.EnableSMTPAuth", "Use SMTP authentication", Flag, MAIL),
    r("EmailSettings.SMTPUsername", "SMTP username", Line, MAIL),
    r("EmailSettings.SMTPPassword", "SMTP password", Secret, MAIL),
    r("EmailSettings.ConnectionSecurity", "Connection security", Choice(SECURITY), MAIL),
    r("EmailSettings.SkipServerCertificateVerification", "Skip certificate verification", Flag, "Email can then be intercepted."),
    f("EmailSettings.SMTPServerTimeout", "Server timeout (seconds)", Int),
];
const PUSH: &[Field] = &[
    f("EmailSettings.SendPushNotifications", "Send push notifications", Flag),
    r("EmailSettings.PushNotificationServer", "Push notification server URL", Line, "Message notifications, with their contents, are sent to this server."),
    f("TeamSettings.MaxNotificationsPerChannel", "Large channel notification threshold", Int),
];
const RATE_LIMITING: &[Field] = &[
    r("RateLimitSettings.Enable", "Enable rate limiting", Flag, "A limit that is too low shuts people out."),
    r("RateLimitSettings.PerSec", "Maximum queries per second", Int, "A limit that is too low shuts people out."),
    r("RateLimitSettings.MaxBurst", "Maximum burst size", Int, "A limit that is too low shuts people out."),
    r("RateLimitSettings.MemoryStoreSize", "Memory store size", Int, LIMITS),
    r("RateLimitSettings.VaryByRemoteAddr", "Vary by remote address", Flag, LIMITS),
    r("RateLimitSettings.VaryByUser", "Vary by user", Flag, LIMITS),
    r("RateLimitSettings.VaryByHeader", "Vary by HTTP header", Line, LIMITS),
];
const LOGGING: &[Field] = &[
    f("LogSettings.EnableConsole", "Log to the console", Flag),
    f("LogSettings.ConsoleLevel", "Console log level", Choice(LOG_LEVELS)),
    f("LogSettings.ConsoleJson", "Console log as JSON", Flag),
    f("LogSettings.EnableFile", "Log to a file", Flag),
    f("LogSettings.FileLevel", "File log level", Choice(LOG_LEVELS)),
    f("LogSettings.FileJson", "File log as JSON", Flag),
    f("LogSettings.FileLocation", "Log directory (on the server)", Line),
    r("LogSettings.EnableWebhookDebugging", "Webhook debugging (logs request bodies)", Flag, "Request bodies, with whatever secrets and messages they carry, are written to the log."),
    f("LogSettings.EnableDiagnostics", "Send diagnostics to Mattermost", Flag),
    f("LogSettings.AdvancedLoggingJSON", "Advanced logging (set on the server)", Fixed),
];
const SESSIONS: &[Field] = &[
    f("ServiceSettings.ExtendSessionLengthWithActivity", "Extend sessions with activity", Flag),
    r("ServiceSettings.TerminateSessionsOnPasswordChange", "End sessions when the password changes", Flag, "Changes when people are signed out."),
    r("ServiceSettings.SessionLengthWebInHours", "Session length, web and email (hours)", Int, "Short sessions sign people out, including you."),
    r("ServiceSettings.SessionLengthMobileInHours", "Session length, mobile (hours)", Int, "Short sessions sign people out."),
    r("ServiceSettings.SessionLengthSSOInHours", "Session length, SSO (hours)", Int, "Short sessions sign people out."),
    f("ServiceSettings.SessionCacheInMinutes", "Session cache (minutes)", Int),
    r("ServiceSettings.SessionIdleTimeoutInMinutes", "Idle timeout (minutes, 0 is off)", Int, "Short timeouts sign people out."),
];
const PERFORMANCE: &[Field] = &[f("MetricsSettings.Enable", "Enable performance monitoring", Flag), f("MetricsSettings.ListenAddress", "Metrics listen address", Line)];
const DEVELOPER: &[Field] = &[
    r("ServiceSettings.EnableTesting", "Enable testing commands", Flag, "Testing commands let users create junk data."),
    r("ServiceSettings.EnableDeveloper", "Enable developer mode", Flag, "Developer mode shows errors and weakens protections."),
    f("ServiceSettings.EnableClientPerformanceDebugging", "Client performance debugging", Flag),
    r("ServiceSettings.AllowedUntrustedInternalConnections", "Allow untrusted internal connections to", Line, "The server may then reach these internal hosts on behalf of users."),
];
const CUSTOMIZATION: &[Field] = &[
    f("TeamSettings.SiteName", "Site name", Line),
    f("TeamSettings.CustomDescriptionText", "Site description", Line),
    f("TeamSettings.EnableCustomBrand", "Enable custom branding", Flag),
    f("TeamSettings.CustomBrandText", "Custom brand text", Long),
    f("SupportSettings.HelpLink", "Help link", Line),
    f("SupportSettings.TermsOfServiceLink", "Terms of use link", Line),
    f("SupportSettings.PrivacyPolicyLink", "Privacy policy link", Line),
    f("SupportSettings.AboutLink", "About link", Line),
    r("SupportSettings.ForgotPasswordLink", "Forgot password link", Line, "People who forgot their password are sent to this address."),
    f("SupportSettings.ReportAProblemType", "Report a problem", Choice(&[("default", "Default"), ("link", "Link"), ("email", "Email"), ("hidden", "Hidden")])),
    f("SupportSettings.ReportAProblemLink", "Report a problem link", Line),
    f("SupportSettings.ReportAProblemMail", "Report a problem email", Line),
    f("SupportSettings.AllowDownloadLogs", "Allow downloading client logs", Flag),
    f("SupportSettings.EnableAskCommunityLink", "Ask community link", Flag),
    f("NativeAppSettings.AppDownloadLink", "Apps download page link", Line),
    f("NativeAppSettings.AndroidAppDownloadLink", "Android app download link", Line),
    f("NativeAppSettings.IosAppDownloadLink", "iOS app download link", Line),
    f("ServiceSettings.EnableDesktopLandingPage", "App download splash page", Flag),
    f("ServiceSettings.EnableTutorial", "Enable tutorial", Flag),
    f("ServiceSettings.EnableOnboardingFlow", "Enable onboarding", Flag),
    f("ThemeSettings.EnableThemeSelection", "People may choose a theme", Flag),
    f("ThemeSettings.AllowCustomThemes", "People may make custom themes", Flag),
    f("ThemeSettings.AllowedThemes", "Allowed themes, one per line: denim, sapphire, quartz, indigo, onyx (empty for all)", List),
    f("ThemeSettings.DefaultTheme", "Default theme", Choice(THEMES)),
    f("ThemeSettings.DefaultFollowOSAppearance", "New accounts follow the system's light or dark mode", Flag),
    f("ThemeSettings.DefaultLightTheme", "Default light theme", Choice(LIGHT_THEMES)),
    f("ThemeSettings.DefaultDarkTheme", "Default dark theme", Choice(DARK_THEMES)),
];
const LOCALIZATION: &[Field] = &[
    f("LocalizationSettings.DefaultServerLocale", "Default server language", Line),
    f("LocalizationSettings.DefaultClientLocale", "Default client language", Line),
    f("LocalizationSettings.AvailableLocales", "Available languages (comma separated, empty for all)", Line),
];
const USERS_TEAMS: &[Field] = &[
    f("TeamSettings.MaxUsersPerTeam", "Maximum users per team", Int),
    f("TeamSettings.MaxChannelsPerTeam", "Maximum channels per team", Int),
    f("TeamSettings.RestrictDirectMessage", "Direct messages with", Choice(&[("any", "Anyone on the server"), ("team", "Members of the same team")])),
    f("TeamSettings.TeammateNameDisplay", "Teammate name display", Choice(&[("username", "Username"), ("nickname_full_name", "Nickname, then full name"), ("full_name", "Full name")])),
    f("TeamSettings.LockTeammateNameDisplay", "Lock teammate name display", Flag),
    f("TeamSettings.LockProfileFieldsForEmailUsers", "Lock profile fields for email users", Choice(&[("none", "None"), ("name_and_username", "Name and username"), ("all", "All")])),
    f("TeamSettings.EnableUserDeactivation", "Users may deactivate themselves", Flag),
    f("TeamSettings.EnableCustomUserStatuses", "Custom statuses", Flag),
    f("TeamSettings.UserStatusAwayTimeout", "Away after (seconds)", Int),
    f("TeamSettings.EnableLastActiveTime", "Show last active time", Flag),
    f("TeamSettings.EnableJoinLeaveMessageByDefault", "Join and leave messages by default", Flag),
    f("PrivacySettings.ShowEmailAddress", "Show email addresses", Flag),
    f("PrivacySettings.ShowFullName", "Show full names", Flag),
    f("ServiceSettings.DeleteAccountLink", "Delete account link", Line),
];
const NOTIFICATIONS: &[Field] = &[
    f("TeamSettings.EnableConfirmNotificationsToChannel", "Confirm @channel and @all", Flag),
    r("EmailSettings.SendEmailNotifications", "Send email notifications", Flag, "Turning this off stops notification email."),
    f("EmailSettings.EnablePreviewModeBanner", "Preview mode banner", Flag),
    f("EmailSettings.EnableEmailBatching", "Batch email notifications", Flag),
    f("EmailSettings.EmailBatchingBufferSize", "Batch buffer size", Int),
    f("EmailSettings.EmailBatchingInterval", "Batch interval (seconds)", Int),
    f("EmailSettings.EmailNotificationContentsType", "Email notification contents", Choice(&[("full", "Full"), ("generic", "Generic")])),
    f("EmailSettings.FeedbackName", "Notification display name", Line),
    f("EmailSettings.FeedbackEmail", "Notification from address", Line),
    f("EmailSettings.ReplyToAddress", "Reply-to address", Line),
    f("EmailSettings.FeedbackOrganization", "Footer mailing address", Line),
    f("SupportSettings.SupportEmail", "Support email", Line),
    f("EmailSettings.PushNotificationContents", "Push notification contents", Choice(&[("generic_no_channel", "Sender only"), ("generic", "Sender and channel"), ("full", "Full message"), ("id_loaded", "Fetched by the app")])),
];
const BANNER: &[Field] = &[
    f("AnnouncementSettings.EnableBanner", "Enable announcement banner", Flag),
    f("AnnouncementSettings.BannerText", "Banner text", Long),
    f("AnnouncementSettings.BannerColor", "Banner color", Line),
    f("AnnouncementSettings.BannerTextColor", "Banner text color", Line),
    f("AnnouncementSettings.AllowBannerDismissal", "Allow dismissing the banner", Flag),
];
const EMOJI: &[Field] = &[f("ServiceSettings.EnableEmojiPicker", "Enable emoji picker", Flag), f("ServiceSettings.EnableCustomEmoji", "Enable custom emoji", Flag)];
const POSTS: &[Field] = &[
    f("ServiceSettings.ThreadAutoFollow", "Follow threads automatically", Flag),
    f("ServiceSettings.CollapsedThreads", "Threaded discussions", Choice(&[("disabled", "Disabled"), ("default_off", "Default off"), ("default_on", "Default on"), ("always_on", "Always on")])),
    f("ServiceSettings.AllowSyncedDrafts", "Sync drafts", Flag),
    f("ServiceSettings.ScheduledPosts", "Scheduled posts", Flag),
    f("ServiceSettings.PostPriority", "Message priority", Flag),
    f("ServiceSettings.AllowPersistentNotifications", "Persistent notifications", Flag),
    f("ServiceSettings.PersistentNotificationMaxRecipients", "Persistent notification recipients", Int),
    f("ServiceSettings.PersistentNotificationIntervalMinutes", "Persistent notification interval (minutes)", Int),
    f("ServiceSettings.PersistentNotificationMaxCount", "Persistent notifications per post", Int),
    f("ServiceSettings.PostEditTimeLimit", "Post edit time limit (seconds, -1 for none)", Int),
    f("ServiceSettings.EnableLinkPreviews", "Website link previews", Flag),
    f("ServiceSettings.RestrictLinkPreviews", "No previews for these domains", Line),
    f("ServiceSettings.EnablePermalinkPreviews", "Message link previews", Flag),
    f("ServiceSettings.EnableSVGs", "SVG previews", Flag),
    f("ServiceSettings.EnableLatex", "LaTeX blocks", Flag),
    f("ServiceSettings.EnableInlineLatex", "Inline LaTeX", Flag),
    f("ServiceSettings.EnableUserTypingMessages", "Typing indicator", Flag),
    f("ServiceSettings.UniqueEmojiReactionLimitPerPost", "Different reactions per post", Int),
    f("DisplaySettings.CustomURLSchemes", "Custom URL schemes, one per line", List),
];
const FILES: &[Field] = &[
    f("FileSettings.EnableFileAttachments", "Allow file sharing", Flag),
    f("ServiceSettings.EnableFileSearch", "Enable file search", Flag),
    f("FileSettings.EnableMobileUpload", "Allow mobile uploads", Flag),
    f("FileSettings.EnableMobileDownload", "Allow mobile downloads", Flag),
];
const PUBLIC_LINKS: &[Field] = &[r("FileSettings.EnablePublicLink", "Enable public file links", Flag, "Anyone who has a link can then read the file without signing in."), f("FileSettings.PublicLinkSalt", "Public link salt", Fixed)];
const NOTICES: &[Field] = &[f("AnnouncementSettings.AdminNoticesEnabled", "Notices for administrators", Flag), f("AnnouncementSettings.UserNoticesEnabled", "Notices for users", Flag)];
const SIGNUP: &[Field] = &[
    r("TeamSettings.EnableUserCreation", "Enable account creation", Flag, SIGN_IN),
    r("TeamSettings.RestrictCreationToDomains", "Restrict new accounts to email domains", Line, SIGN_IN),
    r("TeamSettings.EnableOpenServer", "Open server (anyone may sign up)", Flag, "Anyone who can reach the server may then create an account."),
    f("ServiceSettings.EnableEmailInvitations", "Email invitations", Flag),
];
const EMAIL_AUTH: &[Field] = &[
    r("EmailSettings.EnableSignUpWithEmail", "Create accounts with email", Flag, SIGN_IN),
    r("EmailSettings.RequireEmailVerification", "Require email verification", Flag, SIGN_IN),
    r("EmailSettings.EnableSignInWithEmail", "Sign in with email", Flag, SIGN_IN),
    r("EmailSettings.EnableSignInWithUsername", "Sign in with username", Flag, SIGN_IN),
];
const PASSWORD: &[Field] = &[
    r("PasswordSettings.MinimumLength", "Minimum password length (5 to 72)", Int, PASSWORDS),
    r("PasswordSettings.Lowercase", "Require a lowercase letter", Flag, PASSWORDS),
    r("PasswordSettings.Uppercase", "Require an uppercase letter", Flag, PASSWORDS),
    r("PasswordSettings.Number", "Require a number", Flag, PASSWORDS),
    r("PasswordSettings.Symbol", "Require a symbol", Flag, PASSWORDS),
    r("PasswordSettings.EnableForgotLink", "Offer \"forgot password\"", Flag, SIGN_IN),
    r("ServiceSettings.MaximumLoginAttempts", "Maximum login attempts", Int, "A low number locks accounts after a few typing mistakes."),
];
const MFA: &[Field] = &[
    r("ServiceSettings.EnableMultifactorAuthentication", "Enable multi-factor authentication", Flag, SIGN_IN),
    r("ServiceSettings.EnforceMultifactorAuthentication", "Require multi-factor authentication", Flag, "Everyone, including you, must set it up before doing anything else."),
];
const INTEGRATIONS: &[Field] = &[
    f("ServiceSettings.EnableIncomingWebhooks", "Incoming webhooks", Flag),
    f("ServiceSettings.EnableOutgoingWebhooks", "Outgoing webhooks", Flag),
    f("ServiceSettings.EnableOutgoingOAuthConnections", "Outgoing OAuth connections", Flag),
    f("ServiceSettings.EnableCommands", "Custom slash commands", Flag),
    r("ServiceSettings.EnableOAuthServiceProvider", "OAuth 2.0 service provider", Flag, "Other applications can then ask for access to accounts."),
    r("ServiceSettings.EnableDynamicClientRegistration", "OAuth dynamic client registration", Flag, "Applications can then register themselves."),
    f("ServiceSettings.DCRRedirectURIAllowlist", "Allowed redirect URIs, one per line", List),
    f("ServiceSettings.OutgoingIntegrationRequestsTimeout", "Integration request timeout (seconds)", Int),
    f("ServiceSettings.EnablePostUsernameOverride", "Integrations may override usernames", Flag),
    f("ServiceSettings.EnablePostIconOverride", "Integrations may override pictures", Flag),
    r("ServiceSettings.EnableUserAccessTokens", "Personal access tokens", Flag, "Turning this off stops apps (and this one, if you signed in with a token) that use one."),
    r("ServiceSettings.MaximumPersonalAccessTokenLifetimeDays", "Maximum token lifetime (days, 0 is no limit)", Int, "Tokens past the new limit can stop working, including the one this app may use."),
];
const BOTS: &[Field] = &[f("ServiceSettings.EnableBotAccountCreation", "Allow creating bot accounts", Flag), r("ServiceSettings.DisableBotsWhenOwnerIsDeactivated", "Disable bots when the owner is deactivated", Flag, "Off: someone who leaves can go on using the tokens of their bots after their account is deactivated.")];
const GIF: &[Field] = &[f("ServiceSettings.EnableGifPicker", "Enable GIF picker", Flag)];
const CORS: &[Field] = &[
    r("ServiceSettings.AllowCorsFrom", "Allow cross-origin requests from", Line, "Other websites can then call the API from a signed-in browser."),
    f("ServiceSettings.CorsExposedHeaders", "Exposed headers", Line),
    r("ServiceSettings.CorsAllowCredentials", "Allow credentials", Flag, "Other websites can then use a signed-in browser's session."),
    f("ServiceSettings.CorsDebug", "CORS debug", Flag),
    r("ServiceSettings.FrameAncestors", "Frame ancestors", Line, "Other websites can then show this server inside their pages."),
];
/// Shown on the Plugin Management page. The server never lets uploads be changed over its API; the marketplace address is left to the web console.
const PLUGINS: &[Field] = &[
    r("PluginSettings.Enable", "Enable plugins", Flag, "Turning plugins off stops every one at once, for everyone; turning them on starts the enabled ones."),
    r("PluginSettings.RequirePluginSignature", "Require plugin signature", Flag, "On: plugins without a valid signature are refused, at the latest when the server restarts. Off: plugins nobody signed are accepted too."),
    f("PluginSettings.AutomaticPrepackagedPlugins", "Install enabled prepackaged plugins automatically", Flag),
    f("PluginSettings.EnableMarketplace", "Enable the marketplace", Flag),
    r("PluginSettings.EnableRemoteMarketplace", "Enable the remote marketplace", Flag, "On: the server lists and installs plugins from the outside service at the marketplace address."),
    r("PluginSettings.RestrictUnauthenticatedWebappPlugins", "Restrict plugins available before login", Flag, "Off: anyone who can open the login page is told which plugins are enabled. On: a plugin that works on the login page must say so in its manifest."),
    f("PluginSettings.MarketplaceURL", "Marketplace URL", Fixed),
    f("PluginSettings.EnableUploads", "Plugin uploads (set on the server)", Fixed),
];
const EXPERIMENTAL: &[Field] = &[
    r("ServiceSettings.ExperimentalEnableAuthenticationTransfer", "Allow authentication transfer", Flag, SIGN_IN),
    f("ExperimentalSettings.LinkMetadataTimeoutMilliseconds", "Link metadata timeout (ms)", Int),
    f("TeamSettings.ExperimentalEnableAutomaticReplies", "Automatic replies", Flag),
    f("ServiceSettings.ExperimentalEnableDefaultChannelLeaveJoinMessages", "Default channel join and leave messages", Flag),
    f("ExperimentalSettings.UsersStatusAndProfileFetchingPollIntervalMilliseconds", "Status and profile poll interval (ms)", Int),
    r("TeamSettings.ExperimentalPrimaryTeam", "Primary team", Line, "People may then be kept to this one team."),
    f("ExperimentalSettings.DisableAppBar", "Disable apps bar", Flag),
    f("ExperimentalSettings.DisableRefetchingOnBrowserFocus", "No refetch on browser focus", Flag),
    f("ExperimentalSettings.DisableWakeUpReconnectHandler", "No wake-up reconnect", Flag),
    f("ExperimentalSettings.DelayChannelAutocomplete", "Delay channel autocomplete", Flag),
    f("ExperimentalSettings.YoutubeReferrerPolicy", "YouTube referrer policy", Flag),
    f("ExperimentalSettings.EnableWatermark", "Mobile watermark", Flag),
];

/// Page id (see `pages`) to its settings.
pub const PAGES: &[(&str, &[Field])] = &[
    ("web_server", WEB_SERVER),
    ("database", DATABASE),
    ("file_storage", FILE_STORAGE),
    ("image_proxy", IMAGE_PROXY),
    ("smtp", SMTP),
    ("push", PUSH),
    ("rate_limiting", RATE_LIMITING),
    ("logging", LOGGING),
    ("sessions", SESSIONS),
    ("performance", PERFORMANCE),
    ("developer", DEVELOPER),
    ("customization", CUSTOMIZATION),
    ("localization", LOCALIZATION),
    ("users_teams", USERS_TEAMS),
    ("notifications", NOTIFICATIONS),
    ("banner", BANNER),
    ("emoji", EMOJI),
    ("posts", POSTS),
    ("files", FILES),
    ("public_links", PUBLIC_LINKS),
    ("notices", NOTICES),
    ("signup", SIGNUP),
    ("email_auth", EMAIL_AUTH),
    ("password", PASSWORD),
    ("mfa", MFA),
    ("integrations", INTEGRATIONS),
    ("bots", BOTS),
    ("gif", GIF),
    ("cors", CORS),
    ("plugins", PLUGINS),
    ("experimental", EXPERIMENTAL),
];

/// The setting behind each error of the server's check (`Config.IsValid`): its name without `model.config.is_valid.` and `.app_error`. Errors
/// whose words name the setting (`EmailSettings.FeedbackEmail must be ...`) need no line. Where one error has two settings, the changed one is meant.
pub const ERRORS: &[(&str, &str)] = &[
    ("site_url", "ServiceSettings.SiteURL"),
    ("site_url_email_batching", "ServiceSettings.SiteURL"),
    ("api.config.update_config.clear_siteurl", "ServiceSettings.SiteURL"),
    ("listen_address", "ServiceSettings.ListenAddress"),
    ("listen_address", "MetricsSettings.ListenAddress"),
    ("webserver_security", "ServiceSettings.ConnectionSecurity"),
    ("webserver_mode", "ServiceSettings.WebserverMode"),
    ("tls_cert_file_missing", "ServiceSettings.TLSCertFile"),
    ("tls_key_file_missing", "ServiceSettings.TLSKeyFile"),
    ("read_timeout", "ServiceSettings.ReadTimeout"),
    ("write_timeout", "ServiceSettings.WriteTimeout"),
    ("max_payload_size", "ServiceSettings.MaximumPayloadSizeBytes"),
    ("minimum_desktop_app_version", "ServiceSettings.MinimumDesktopAppVersion"),
    ("login_attempts", "ServiceSettings.MaximumLoginAttempts"),
    ("outgoing_integrations_request_timeout", "ServiceSettings.OutgoingIntegrationRequestsTimeout"),
    ("dcr_redirect_uri_allowlist", "ServiceSettings.DCRRedirectURIAllowlist"),
    ("max_personal_access_token_lifetime_days", "ServiceSettings.MaximumPersonalAccessTokenLifetimeDays"),
    ("collapsed_threads", "ServiceSettings.CollapsedThreads"),
    ("collapsed_threads.autofollow", "ServiceSettings.ThreadAutoFollow"),
    ("persistent_notifications_count", "ServiceSettings.PersistentNotificationMaxCount"),
    ("persistent_notifications_interval", "ServiceSettings.PersistentNotificationIntervalMinutes"),
    ("persistent_notifications_recipients", "ServiceSettings.PersistentNotificationMaxRecipients"),
    ("sql_idle", "SqlSettings.MaxIdleConns"),
    ("sql_max_conn", "SqlSettings.MaxOpenConns"),
    ("sql_query_timeout", "SqlSettings.QueryTimeout"),
    ("sql_analytics_query_timeout", "SqlSettings.AnalyticsQueryTimeout"),
    ("sql_conn_max_lifetime_milliseconds", "SqlSettings.ConnMaxLifetimeMilliseconds"),
    ("sql_conn_max_idle_time_milliseconds", "SqlSettings.ConnMaxIdleTimeMilliseconds"),
    ("file_driver", "FileSettings.DriverName"),
    ("directory", "FileSettings.Directory"),
    ("max_file_size", "FileSettings.MaxFileSize"),
    ("extract_content_timeout", "FileSettings.ExtractContentTimeout"),
    ("image_proxy_type", "ImageProxySettings.ImageProxyType"),
    ("email_security", "EmailSettings.ConnectionSecurity"),
    ("email_batching_buffer_size", "EmailSettings.EmailBatchingBufferSize"),
    ("email_batching_interval", "EmailSettings.EmailBatchingInterval"),
    ("email_notification_contents_type", "EmailSettings.EmailNotificationContentsType"),
    ("rate_mem", "RateLimitSettings.MemoryStoreSize"),
    ("rate_sec", "RateLimitSettings.PerSec"),
    ("max_burst", "RateLimitSettings.MaxBurst"),
    ("password_length", "PasswordSettings.MinimumLength"),
    ("sitename_length", "TeamSettings.SiteName"),
    ("max_users", "TeamSettings.MaxUsersPerTeam"),
    ("max_channels", "TeamSettings.MaxChannelsPerTeam"),
    ("max_notify_per_channel", "TeamSettings.MaxNotificationsPerChannel"),
    ("restrict_direct_message", "TeamSettings.RestrictDirectMessage"),
    ("teammate_name_display", "TeamSettings.TeammateNameDisplay"),
    ("lock_profile_fields", "TeamSettings.LockProfileFieldsForEmailUsers"),
    ("user_status_away_timeout", "TeamSettings.UserStatusAwayTimeout"),
    ("report_a_problem_link.invalid", "SupportSettings.ReportAProblemLink"),
    ("report_a_problem_link.missing", "SupportSettings.ReportAProblemLink"),
    ("report_a_problem_mail.invalid", "SupportSettings.ReportAProblemMail"),
    ("report_a_problem_mail.missing", "SupportSettings.ReportAProblemMail"),
    ("theme_settings.default_light_theme", "ThemeSettings.DefaultLightTheme"),
    ("theme_settings.default_dark_theme", "ThemeSettings.DefaultDarkTheme"),
    ("localization.available_locales", "LocalizationSettings.AvailableLocales"),
    ("display.custom_url_schemes", "DisplaySettings.CustomURLSchemes"),
    ("link_metadata_timeout", "ExperimentalSettings.LinkMetadataTimeoutMilliseconds"),
];
