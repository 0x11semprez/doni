mod builtin;
mod plugin;

pub use builtin::{DelayEffect, Effect, EqEffect, GainEffect, ReverbEffect};
pub use plugin::{EffectPlugin, PluginLoader};
