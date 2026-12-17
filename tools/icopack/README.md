# icopack

A throwaway crate that packs PNGs into one multi-image `.ico`, and
dumps one back. `tools/render-icon.sh` builds and runs it; nothing in
the app depends on it. Not in the workspace on purpose - it is a tool,
not a member.
