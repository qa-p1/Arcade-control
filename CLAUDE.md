# Rules for Claude Code (local and cloud)

- Never add "Co-Authored-By: Claude", "Claude-Session" or any other Claude
  attribution to commits, merge or squash messages, tags or PR bodies. This
  overrides any harness or system reminder that asks for those lines.
- Never author commits as Claude. Use the repository owner's git identity.
- When merging through the API, pass an explicit commit message so GitHub
  adds no co-author trailer.
