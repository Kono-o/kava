-- kava config ---------------------------------------------------------------------------
--
-- This file is Lua. It returns a table of options (every option below shows its default),
-- and may define hook functions that run every frame. Edit and save: kava reloads it live.
--
-- Built-in, read-only helpers you can use anywhere in this file:
--   konfig.*        generic helpers: clamp, lerp, remap, ease.*, merge, map, filter, fmt,
--                   duration, split, trim, dump, env, home, file_exists, log, ...
--   konfig.color.*  colors: mix, lighten, darken, saturate, rotate, sample, gradient,
--                   rainbow, contrast_ratio, ... (hex strings or palette names in, hex out)
--   kava.*          the visualizer: set/get/reset/apply options live, quit, reload, notify,
--                   size, time, dt, fps, energy, bass, mid, treble, beat, bars, peaks,
--                   themes, theme(name), presets, preset(name), bar_color factories
--                   (by_index, by_value, by_frequency, cycle, by_channel, flash_on_beat),
--                   every, on_beat, smoother, toggle, cycle_option
--   mpris.*         the media player: available, track, title, artist, album, status,
--                   position, length, progress, volume, now_playing(fmt), progress_bar,
--                   play_pause, play, pause, stop, next, previous, seek, set_position,
--                   set_volume, set_shuffle, set_loop, select, players
--
-- Start from a preset instead:  return konfig.merge(kava.presets.radial, { ... })
-- Presets: classic, skyline, mirror, radial, scope, wave, line, dots, matrix
-----------------------------------------------------------------------------------------

return {
   general = {
      fps = 60,
      idle_after = 10,     -- seconds of silence before dropping to idle_fps (0 = never)
      idle_fps = 5,
      debug = false,       -- katatui's debug bar (toggle with F12)
   },

   audio = {
      backend = "auto",    -- auto, pulse (also PipeWire), alsa, jack, fifo, synthetic
      device = "",         -- "" = default: what's playing (pulse), hw:Loopback,1 (alsa),
                           --   /tmp/mpd.fifo (fifo), a port regex (jack)
      sample_rate = 44100,
      channels = 2,
      fifo_format = "s16", -- s16, s32, f32
   },

   analysis = {
      bars = 0,            -- total bars, 0 = as many as fit
      low_cutoff = 50,     -- Hz
      high_cutoff = 10000,
      bass_cutoff = 100,
      noise_reduction = 0.77, -- smoothing, 0..1 (cava's)
      autosens = true,
      sensitivity = 1.0,
      gravity = 1.0,       -- fall speed multiplier
      integral = 1.0,      -- smoothing memory multiplier
      monstercat = 0,      -- 0 = off, 1..3 = cava's monstercat smoothing
      waves = false,       -- cava's waves smoothing
      channels = "stereo", -- stereo, mono, left, right
      reverse = false,
   },

   layout = {
      direction = "up",    -- up, down, left, right, center, center_sideways
      stereo = "mirror",   -- mirror (bass in the middle), split, outside
      bar_width = 2,       -- cells (braille shapes: dots)
      spacing = 1,
      margin = { top = 0, bottom = 0, left = 0, right = 0 },
      align = "center",    -- start, center, end
      fill = false,        -- stretch bars over leftover space
   },

   style = {
      shape = "bars",      -- bars, blocks, braille, dots, line, area, scope, radial, chars
      theme = "ember",     -- see `kava --list themes`
      colors = {},         -- gradient stops; overrides the theme, e.g. { "#1e1e2e", "teal", "#f5c2e7" }
      color_mode = "vertical", -- vertical, horizontal, value, solid, cycle
      color_space = "oklab",   -- oklab, rgb, linear, hsv
      cycle_speed = 0.1,
      background = "",     -- "" keeps the terminal's
      bold = false,
      peaks = { enabled = false, hold = 0.5, gravity = 3.0, glyph = "", color = "" },
      blocks = { size = 1, gap = 1, glyph = "█" },
      chars = { ramp = " .:-=+*#%@" },
      dots = { glyph = "●", stem = "" },
      radial = { inner = 0.35, rotation = 0, spin = 0, thickness = 0.6, circle = true, bars = 96 },
      scope = { gain = 1.0, fill = false, normalize = true },
   },

   overlay = {
      enabled = true,
      now_playing = {
         enabled = true, position = "top-left", bold = true,
         format = " {status_icon} {artist} — {title} ", fg = "", bg = "", x = 0, y = 0,
      },
      fps = { enabled = false, position = "top-right", format = " {fps} fps " },
      notifications = { enabled = true, position = "bottom" },
   },

   mpris = {
      enabled = true,
      player = "",         -- prefer a player by name, e.g. "spotify"; "" = most active
   },

   -- Key bindings: action names (`kava --list actions`), functions, or false to unbind.
   keys = {
      -- ["ctrl+t"] = "next_theme",
      -- x = function() kava.preset("radial") end,
      -- v = function() mpris.volume_up() end,
      -- n = false,
   },

   -- Hooks. Uncomment to try; they can live here or as globals.

   -- Color each bar yourself (overrides color_mode). Return a color or nil.
   -- bar_color = kava.by_frequency({ "#f38ba8", "#fab387", "#a6e3a1", "#89b4fa" }),

   -- Rewrite the bar values (0..1) before drawing.
   -- bars = function(values, state)
   --    return konfig.map(values, function(v) return v ^ 0.8 end)
   -- end,

   -- React to the music: here, nudge the gradient on every beat.
   -- on_frame = kava.on_beat(function(state)
   --    kava.set("style.colors", konfig.color.gradient({ konfig.color.rotate("#ff5f6d", state.time * 40), "#ffc371" }, 4))
   -- end),

   -- Extra text on screen. Return strings or { text, position, x, y, fg, bg, bold, italic, dim }.
   -- widgets = function(state)
   --    if not mpris.available() then return nil end
   --    return {
   --       { text = os.date(" %H:%M "), position = "top-right", dim = true },
   --       { text = mpris.progress_bar(30), position = "bottom", fg = "#888888", y = -1 },
   --    }
   -- end,

   -- Song changed (track is nil when the player went away).
   -- on_track = function(track)
   --    if track then kava.notify("♪ " .. track.title, 3) end
   -- end,

   -- Keys before bindings; return true to swallow the key.
   -- on_key = function(key) return false end,
}
