use super::{ACCEPTED, lua_string};
use crate::LOG_SOURCE;
use nova_desktop_info::NAMESPACE_PREFIX;
use nova_log::Logger;
use std::sync::atomic::{AtomicBool, Ordering};

const NAME: &str = "nova-no-anim";

#[derive(Default)]
pub(super) struct LayerRule {
    refusal_logged: AtomicBool,
}

impl LayerRule {
    pub(super) fn set(
        &self,
        ask: &mut impl FnMut(&str) -> Result<String, String>,
        logger: &Logger,
    ) -> Result<(), String> {
        let answer = ask(&request())?;
        let answer = answer.trim();
        if answer == ACCEPTED {
            logger.info(LOG_SOURCE, &format!("set Hyprland's {NAME} layer rule"));
        } else if !self.refusal_logged.swap(true, Ordering::Relaxed) {
            logger.warn(
                LOG_SOURCE,
                &format!("Hyprland refused the {NAME} layer rule, so it adds its own animation to Nova's: {answer}"),
            );
        }
        Ok(())
    }
}

// A rule set again under its name replaces the one before it, and one without a name is added beside it:
// https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/lua/bindings/LuaBindingsConfigRules.cpp#L1273-L1281
fn request() -> String {
    let namespace = format!("^({NAMESPACE_PREFIX}.*)$");
    format!(
        "eval hl.layer_rule({{ name = {}, match = {{ namespace = {} }}, no_anim = true }})",
        lua_string(NAME),
        lua_string(&namespace)
    )
}

#[cfg(test)]
mod tests;
