-- kava's MPRIS helpers (compiled in; the config sees a read-only `mpris` table).
local raw = ...
local mpris = {}
for k, v in pairs(raw) do mpris[k] = v end

--- Format the current track with konfig.fmt. Fields: title, artist, album, status,
--- status_icon, player, position, length (as m:ss), progress (0..1), percent, volume.
--- Returns `fallback` (default "") when nothing is playing.
function mpris.now_playing(fmt, fallback)
   local t = raw.track()
   if not t or t.title == "" then return fallback or "" end
   return konfig.fmt(fmt or "{artist} — {title}", t)
end

--- A text progress bar of `width` cells.
function mpris.progress_bar(width, full, empty)
   width = width or 20
   local n = math.floor(raw.progress() * width + 0.5)
   return string.rep(full or "━", n) .. string.rep(empty or "─", width - n)
end

function mpris.toggle_shuffle() raw.set_shuffle(not raw.shuffle()) end

function mpris.cycle_loop()
   local nxt = { none = "track", track = "playlist", playlist = "none" }
   raw.set_loop(nxt[raw.loop_status()] or "none")
end

function mpris.volume_up(step) raw.set_volume(math.min(1, raw.volume() + (step or 0.05))) end
function mpris.volume_down(step) raw.set_volume(math.max(0, raw.volume() - (step or 0.05))) end

return mpris
