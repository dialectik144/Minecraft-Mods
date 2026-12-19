//! `ServerProfileGate`: one master switch deciding which safety tiers may
//! run *right now*. Profile switching is instant and fails closed:
//! whenever context is missing/hostile, only `Cosmetic` modules survive.
//!
//! Anti-cheat posture (compliance, not evasion — nothing here spoofs,
//! hides, or bypasses server checks; gated modules simply refuse to run
//! where they aren't permitted, which is the only durable protection):
//! * unknown servers (no declared mod policy) are treated as unconsenting
//!   for `ServerPermitted` and `SingleplayerOnly` tiers;
//! * an explicit server veto (`Some(false)`) strips everything above
//!   `Cosmetic` when online, even under `ModFriendly`;
//! * `ServerPermitted` needs `Some(true)` or real singleplayer/LAN;
//! * re-validated on every tick (watchdog), so a mid-session rule or
//!   context change (leaving LAN, server revoking consent) kills
//!   offending modules within one tick, audit-logged by the runtime.

use crate::module::*;
use crate::registry::ModuleRegistry;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Profile {
    /// Cosmetics only. The safe fallback for any unknown server.
    AlwaysSafe,
    /// Cosmetics + QoL + server-permitted, unless the server says no.
    ModFriendly,
    /// Everything, but *only* where singleplayer/LAN actually holds.
    SingleplayerOnly,
}

impl Profile {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "AlwaysSafe" | "always-safe" | "always_safe" => Some(Profile::AlwaysSafe),
            "ModFriendly" | "mod-friendly" | "mod_friendly" => Some(Profile::ModFriendly),
            "SingleplayerOnly" | "singleplayer-only" | "singleplayer_only" => Some(Profile::SingleplayerOnly),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Profile::AlwaysSafe => "AlwaysSafe",
            Profile::ModFriendly => "ModFriendly",
            Profile::SingleplayerOnly => "SingleplayerOnly",
        }
    }
}
impl fmt::Display for Profile { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{}", self.as_str()) } }
impl Default for Profile { fn default() -> Self { Profile::AlwaysSafe } }

/// Where we currently are, as far as the menu is allowed to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ServerContext {
    pub singleplayer_or_lan: bool,
    pub server_permits_mods: Option<bool>,
}

impl ServerContext {
    pub fn from_world(w: &dyn WorldView) -> Self {
        Self { singleplayer_or_lan: w.is_singleplayer_or_lan(), server_permits_mods: w.server_permits_mods() }
    }
    pub fn unknown() -> Self { Self::default() }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateReport {
    /// Profile actually enforced (may be a safe downgrade of the request).
    pub effective: Profile,
    /// Requested profile, kept for UI display ("requested ModFriendly,
    /// running AlwaysSafe: server forbids mods").
    pub requested: Profile,
    /// Modules force-disabled by this application of the gate.
    pub disabled: Vec<String>,
    pub downgrade_reason: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct ServerProfileGate {
    pub requested: Profile,
}

impl Default for ServerProfileGate {
    fn default() -> Self { Self { requested: Profile::AlwaysSafe } }
}

impl ServerProfileGate {
    pub fn new(requested: Profile) -> Self { Self { requested } }

    /// The profile we may actually run in `ctx`. Fails closed everywhere:
    /// unknown context is treated as "a server that hasn't consented".
    /// (`effective` is for display/reporting; `allows` is authoritative
    /// per-tier because `ModFriendly` on an unknown server still allows
    /// QoL while withholding `ServerPermitted`.)
    pub fn effective(&self, ctx: ServerContext) -> (Profile, Option<String>) {
        match self.requested {
            Profile::AlwaysSafe => (Profile::AlwaysSafe, None),
            Profile::ModFriendly => {
                if ctx.server_permits_mods == Some(false) && !ctx.singleplayer_or_lan {
                    (Profile::AlwaysSafe, Some("server does not permit mods".into()))
                } else {
                    (Profile::ModFriendly, None)
                }
            }
            Profile::SingleplayerOnly => {
                if ctx.singleplayer_or_lan {
                    (Profile::SingleplayerOnly, None)
                } else {
                    (Profile::AlwaysSafe, Some("SingleplayerOnly requested outside singleplayer/LAN".into()))
                }
            }
        }
    }

    /// Authoritative per-tier decision for a requested profile + context.
    pub fn allows(&self, tier: SafetyTier, ctx: ServerContext) -> bool {
        Self::tier_allowed(self.requested, tier, ctx)
    }

    fn tier_allowed(requested: Profile, tier: SafetyTier, ctx: ServerContext) -> bool {
        // Server veto wins over everything except cosmetics (and is
        // meaningless on your own singleplayer/LAN, where you are the server).
        let vetoed = ctx.server_permits_mods == Some(false) && !ctx.singleplayer_or_lan;
        match tier {
            SafetyTier::Cosmetic => true,
            SafetyTier::Qol => match requested {
                Profile::AlwaysSafe => false,
                Profile::ModFriendly | Profile::SingleplayerOnly => !vetoed,
            },
            SafetyTier::ServerPermitted => match requested {
                Profile::AlwaysSafe => false,
                // Explicit consent or your own world only. Unknown != consent.
                Profile::ModFriendly | Profile::SingleplayerOnly => {
                    ctx.singleplayer_or_lan || ctx.server_permits_mods == Some(true)
                }
            },
            SafetyTier::SingleplayerOnly => {
                requested == Profile::SingleplayerOnly && ctx.singleplayer_or_lan
            }
        }
    }

    /// Allocation-free watchdog probe: does any enabled module currently
    /// violate the gate? Called every tick by the runtime.
    pub fn has_violations(&self, registry: &ModuleRegistry, ctx: ServerContext) -> bool {
        registry.iter().any(|e| e.enabled && !self.allows(e.module.tier(), ctx))
    }

    /// Apply the gate *now*: disable every enabled module the effective
    /// profile forbids, calling its `on_disable`. Safe to call on every
    /// server hop and on every profile change; a no-op when compliant.
    pub fn apply(&self, registry: &mut ModuleRegistry, ctx: ServerContext, world: &mut dyn WorldView) -> GateReport {
        let (eff, mut reason) = self.effective(ctx);
        let mut disabled = Vec::new();
        // Collect first: set_enabled borrows registry mutably.
        let victims: Vec<&'static str> = registry.iter()
            .filter(|e| e.enabled && !self.allows(e.module.tier(), ctx))
            .map(|e| e.module.id())
            .collect();
        if !victims.is_empty() && reason.is_none() {
            reason = Some("enabled modules exceed current profile/server consent".into());
        }
        for id in victims {
            if registry.set_enabled(id, false, world) { disabled.push(id.to_string()); }
        }
        GateReport { effective: eff, requested: self.requested, disabled, downgrade_reason: reason }
    }

    /// Convenience: re-derive context from the world and apply. Call at
    /// session join and whenever the user flips the master switch.
    pub fn apply_from_world(&self, registry: &mut ModuleRegistry, world: &mut dyn WorldView) -> GateReport {
        let ctx = ServerContext::from_world(world);
        self.apply(registry, ctx, world)
    }

    /// Instant profile switch (the master switch in the ClickGUI header).
    pub fn switch(&mut self, next: Profile, registry: &mut ModuleRegistry, world: &mut dyn WorldView) -> GateReport {
        self.requested = next;
        self.apply_from_world(registry, world)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn allows(p: Profile, ctx: ServerContext, t: SafetyTier) -> bool {
        ServerProfileGate::new(p).allows(t, ctx)
    }
    #[test]
    fn always_safe_is_cosmetic_only() {
        let ctx = ServerContext::unknown();
        assert!(allows(Profile::AlwaysSafe, ctx, SafetyTier::Cosmetic));
        assert!(!allows(Profile::AlwaysSafe, ctx, SafetyTier::Qol));
        assert!(!allows(Profile::AlwaysSafe, ctx, SafetyTier::ServerPermitted));
        assert!(!allows(Profile::AlwaysSafe, ctx, SafetyTier::SingleplayerOnly));
    }
    #[test]
    fn mod_friendly_honours_server_veto() {
        let unknown = ServerContext::unknown();
        let consented = ServerContext { singleplayer_or_lan: false, server_permits_mods: Some(true) };
        let veto = ServerContext { singleplayer_or_lan: false, server_permits_mods: Some(false) };
        let lan = ServerContext { singleplayer_or_lan: true, server_permits_mods: Some(false) };
        // Unknown server = unconsenting for ServerPermitted; QoL still fine.
        assert!(!allows(Profile::ModFriendly, unknown, SafetyTier::ServerPermitted));
        assert!(allows(Profile::ModFriendly, unknown, SafetyTier::Qol));
        assert!(allows(Profile::ModFriendly, consented, SafetyTier::ServerPermitted));
        assert!(!allows(Profile::ModFriendly, veto, SafetyTier::Qol));
        assert!(allows(Profile::ModFriendly, veto, SafetyTier::Cosmetic));
        // Your own LAN: the server's veto is meaningless, you are the server.
        assert!(allows(Profile::ModFriendly, lan, SafetyTier::ServerPermitted));
    }
    #[test]
    fn singleplayer_only_fails_closed_offline() {
        let online = ServerContext::unknown();
        let sp = ServerContext { singleplayer_or_lan: true, server_permits_mods: None };
        assert!(!allows(Profile::SingleplayerOnly, online, SafetyTier::SingleplayerOnly));
        assert!(allows(Profile::SingleplayerOnly, online, SafetyTier::Cosmetic));
        assert!(allows(Profile::SingleplayerOnly, sp, SafetyTier::SingleplayerOnly));
    }
}
