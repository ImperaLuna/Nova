-- Nova's Hyprland rules for a Lua config (all of 0.57), written by
-- `nova setup` to ~/.config/nova/hyprland.lua (or loaded by the home-manager
-- module) and required from Hyprland's hyprland.lua. hyprland.conf beside
-- this file says the same in the old format.

hl.config({
    misc = {
        -- Hyprland refuses a new lock screen after the one holding the lock
        -- stopped, so a lock screen that crashes or restarts leaves the
        -- session locked with nothing to type into. With this, novad's
        -- restarted UI locks again.
        allow_session_lock_restore = true,
        -- Hyprland ignores an app asking to be focused (xdg-activation), so
        -- a link opened from another app or from Nova loads in the browser
        -- but leaves it hidden on another workspace or behind a special
        -- workspace. With this, Hyprland focuses it, switching workspace
        -- and closing the special one, as niri does by default.
        focus_on_activate = true,
    },
})
