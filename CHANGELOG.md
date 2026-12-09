# Prism Engine

## 1.2.1 (2026-12-09)

- People and cars near the player no longer stay faceless low-detail models on cards under 10 GB. The streamed
  memory budget there (a third of the card, or the launcher's 2500 MB) filled up and the game's loads of their
  models were refused; now a full budget is raised in 256 MB steps while the card has free memory, up to half of
  the card's budget and never past the game's own. The log says each raise ("its budget raised").

## 1.2 (2026-12-07)

- New base: larp-amd amd-4.6, with everything fixed there since the last Prism Engine (Larp v1.1.11).
- Speed changes of the old Prism Engine brought over: the longest recording goes first, driver compiling
  kept off the game's processors, constants as real constant buffers, split mesh programs, cheaper
  uploads and barriers, denormals flushed, whole-program optimization.
- Everything renamed to Prism Engine. Settings and shader cache of amd-4.6 are kept.

Changes before that: the git history.
