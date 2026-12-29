# Concept: a server for AI agents

> **Built.** The help is in `docs/guide/ai-agents.md`.

`raw-power --mcp [folder]` starts the app without a window. An AI agent talks to it with the Model
Context Protocol (MCP), over the standard input and output, and develops the photos in the folder.

## Decisions

| Question | Answer |
|---|---|
| Open a folder, as in the app? | **No.** The agent names files and folders in each call. A current folder would only be something to get wrong. |
| Which files? | Only those in the folder from the command line, also after following links. |
| How does the agent see its work? | Each edit returns a picture and numbers. The picture is made by the same shader as in the app. |
| What does it measure? | Facts and where they are, no verdicts: lost areas may be the sun, and a blurred background can be intended. |
| The app is open? | The agent can read, but not save: the app keeps edits in memory, and could overwrite those of the agent. Both use a lock on `app.lock`. |
| What the user has edited? | Stays, unless the agent sets `overwrite_user_edits`. |
| Undo? | The entry `agent` in the sidecar has the edits before and after the agent. If they are no longer those from after, the user has changed them, and they are the user's again. |
| Location? | Never told to the agent. |

## Files

| File | Contents |
|---|---|
| `mcp.rs` | The protocol. No dependency, as only a small part is needed |
| `agent.rs` | The tools |
| `analysis.rs` | Lost areas, noise and sharpness |
| `lock.rs` | Whether the app is open |

## Protocol

Since version 2026-07-28, there is no handshake: each request tells its version. Older clients still
send `initialize`. The server understands both.

Agents wait for different times. Codex gives up after 60 seconds, so tools for many photos stop after
35 seconds and return the rest as `remaining`. The export runs in the background.

Answers should be below a megabyte, so pictures have 1024 pixels, and more compression if necessary.

## Sharpness

A sharp edge changes from dark to bright within two pixels, a soft one takes longer. For each pixel on
an edge, `analysis.rs` compares the change over 2 and over 8 pixels. This does not depend on how
strong the edge is. The result is a map of 6 × 4 cells, as only somebody who sees the photo knows
where it should be sharp. It is only comparable between similar photos.

In a series with a hen, the best cell is at its head in the two sharp photos. In the third one, the hen
moved, and the best cell is the grass behind it. A single number would have preferred that photo.

## Later

- Gradients and radial masks, removing dust, and the perspective
- Showing the work of the agent in the open app
- Marking the sharpest photo of a group in the app
