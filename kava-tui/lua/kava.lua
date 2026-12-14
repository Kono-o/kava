-- kava's built-in Lua helpers. This file is compiled into kava: your config sees the
-- resulting read-only `kava` table, so nothing here can be deleted or changed by accident.
local raw = ...
local kava = {}
for k, v in pairs(raw) do kava[k] = v end

local color = konfig.color

--- Named color themes: kava.themes.aurora.colors, kava.themes.nord.background, ...
kava.themes = raw.themes()
--- Theme names in cycling order.
kava.theme_names = raw.theme_names()

--- Switch to a built-in theme (clears custom colors and background).
function kava.theme(name)
   if not kava.themes[name] then
      error("unknown theme '" .. tostring(name) .. "' (see kava.theme_names)", 2)
   end
   kava.set("style.colors", nil)
   kava.set("style.background", nil)
   kava.set("style.theme", name)
end

--- Ready-made option sets. Use as a base: `return konfig.merge(kava.presets.radial, { ... })`
--- or switch at runtime with kava.preset(name).
kava.presets = {
   classic = {
      layout = { direction = "up", bar_width = 2, spacing = 1 },
      style = { shape = "bars", color_mode = "vertical" },
   },
   skyline = {
      layout = { bar_width = 3, spacing = 1 },
      style = { shape = "blocks", blocks = { size = 1, gap = 1 }, peaks = { enabled = true }, color_mode = "vertical" },
   },
   mirror = {
      layout = { direction = "center", bar_width = 1, spacing = 1 },
      style = { shape = "bars", color_mode = "horizontal" },
   },
   radial = {
      style = { shape = "radial", color_mode = "value", radial = { spin = 8, inner = 0.4 }, peaks = { enabled = true } },
   },
   scope = {
      style = { shape = "scope", color_mode = "value" },
   },
   wave = {
      layout = { direction = "center", bar_width = 1, spacing = 0 },
      style = { shape = "area", color_mode = "horizontal" },
   },
   line = {
      layout = { bar_width = 2, spacing = 0 },
      style = { shape = "line", color_mode = "value", peaks = { enabled = false } },
   },
   dots = {
      layout = { bar_width = 1, spacing = 1 },
      style = { shape = "dots", color_mode = "horizontal", dots = { glyph = "●", stem = "·" } },
   },
   matrix = {
      layout = { bar_width = 1, spacing = 1 },
      style = { shape = "chars", theme = "matrix", chars = { ramp = " .:-=+*#%@" } },
   },
}

--- Apply a preset at runtime.
function kava.preset(name)
   local p = kava.presets[name]
   if not p then
      error("unknown preset '" .. tostring(name) .. "'", 2)
   end
   kava.apply(p)
end

-- bar_color factories -------------------------------------------------------------------
-- Each returns a function suitable as `bar_color = ...` in your config.

--- Color by position across the screen.
function kava.by_index(colors, space)
   return function(bar)
      local t = bar.count > 1 and (bar.index - 1) / (bar.count - 1) or 0
      return color.sample(colors, t, space)
   end
end

--- Color by loudness.
function kava.by_value(colors, space)
   return function(bar) return color.sample(colors, bar.value, space) end
end

--- Color by frequency, on a log scale between `lo` and `hi` Hz.
function kava.by_frequency(colors, lo, hi, space)
   local llo, lhi = math.log(lo or 50), math.log(hi or 10000)
   return function(bar)
      local t = (math.log(math.max(bar.freq, 1)) - llo) / (lhi - llo)
      return color.sample(colors, t, space)
   end
end

--- Colors scrolling across the bars, `speed` gradient-widths per second.
function kava.cycle(colors, speed, space)
   speed = speed or 0.1
   return function(bar)
      return color.sample(colors, (bar.index - 1) / bar.count + bar.time * speed, space, "repeat")
   end
end

--- One color per channel.
function kava.by_channel(left, right, mono)
   return function(bar)
      if bar.channel == "right" then return right end
      if bar.channel == "mono" then return mono or left end
      return left
   end
end

--- Flash: blend `base(bar)` toward `flash` for `duration` seconds after each beat.
function kava.flash_on_beat(base, flash, duration)
   duration = duration or 0.15
   local last = -math.huge
   return function(bar)
      if bar.index == 1 and kava.beat() then last = bar.time end
      local c = type(base) == "function" and base(bar) or base
      local k = 1 - (bar.time - last) / duration
      if k > 0 then return color.mix(c, flash, k) end
      return c
   end
end

-- hook helpers ------------------------------------------------------------------------------

--- Wrap `fn` so it runs at most once every `seconds`.
function kava.every(seconds, fn)
   local last = -math.huge
   return function(...)
      local t = kava.time()
      if t - last >= seconds then
         last = t
         return fn(...)
      end
   end
end

--- Wrap `fn` so it only runs on frames where a beat was detected.
function kava.on_beat(fn)
   return function(...)
      if kava.beat() then return fn(...) end
   end
end

--- An exponential smoother: `local s = kava.smoother(8)` then `s(target)` each frame.
function kava.smoother(speed, initial)
   local v = initial or 0
   return function(target)
      v = v + (target - v) * math.min(1, kava.dt() * (speed or 8))
      return v
   end
end

--- Flip a boolean option.
function kava.toggle(path)
   kava.set(path, not kava.get(path))
end

--- Step an option through a list of values.
function kava.cycle_option(path, options)
   local cur, i = kava.get(path), 0
   for k, v in ipairs(options) do
      if v == cur then i = k end
   end
   kava.set(path, options[i % #options + 1])
end

return kava
