# Let an AI agent edit

An AI agent, such as Claude or Codex, can develop your photos with Raw Power. You tell it what you
want, for example "develop the photos of our trip to Italy", and check the result in the app.

The agent can look at photos, measure them, change the edits, rate and export. It never changes or
deletes a photo.

!!! warning "The agent sends pictures to its provider"

    To see your photos, the agent sends small pictures and camera data to the company behind it,
    unless its AI model runs on your own computer. Only let it into folders whose photos you are
    willing to share, and think of family photos. Raw Power itself sends nothing, and never tells
    the agent where a photo was taken.

## Set it up

Raw Power has a server for the "Model Context Protocol" (MCP), which most agents understand. The
agent starts it by itself with this command:

```sh
raw-power --mcp /home/me/Photos/Italy
```

You need two things for the setup:

- **The path of the app**, if the command `raw-power` alone does not work. For example,
  `/home/me/Apps/RawPower-1.0.0-x86_64.AppImage`, or `C:\Program Files\Raw Power\raw-power.exe`.
- **The folder with the photos.** The agent can only see and change what is in it, including its
  subfolders. Write the full path, as `~` does not work everywhere.

Your agent must be able to look at pictures. This is the case for all large models, but not for all
that run on your own computer.

=== "Claude Code"

    Run this once:

    ```sh
    claude mcp add --scope user raw-power -- raw-power --mcp /home/me/Photos/Italy
    ```

    To check it, enter `/mcp` in Claude Code. `raw-power` should be connected.

=== "Claude Desktop"

    1.  Open the settings, choose "Developer" and click "Edit Config".
    2.  Add this to the file it shows:

        ```json
        {
          "mcpServers": {
            "raw-power": {
              "command": "raw-power",
              "args": ["--mcp", "/home/me/Photos/Italy"]
            }
          }
        }
        ```

    3.  Quit Claude Desktop completely, and start it again.

=== "Codex"

    Run this once. It also works for the Codex extension in your editor, and for the ChatGPT desktop
    app, as they share their settings:

    ```sh
    codex mcp add raw-power -- raw-power --mcp /home/me/Photos/Italy
    ```

    Codex gives up on a tool after a minute. If this happens with your photos, open
    `~/.codex/config.toml` and add a line to the entry:

    ```toml
    [mcp_servers.raw-power]
    command = "raw-power"
    args = ["--mcp", "/home/me/Photos/Italy"]
    tool_timeout_sec = 300
    ```

=== "Gemini CLI"

    Add this to `~/.gemini/settings.json`:

    ```json
    {
      "mcpServers": {
        "raw-power": {
          "command": "raw-power",
          "args": ["--mcp", "/home/me/Photos/Italy"],
          "timeout": 300000
        }
      }
    }
    ```

    To check it, run `gemini mcp list`.

=== "OpenCode"

    Add this to `~/.config/opencode/opencode.json`:

    ```json
    {
      "$schema": "https://opencode.ai/config.json",
      "mcp": {
        "raw-power": {
          "type": "local",
          "command": ["raw-power", "--mcp", "/home/me/Photos/Italy"]
        }
      }
    }
    ```

    From version 2 on, there is one more level: put `"raw-power"` into `"servers"`, and that into
    `"mcp"`.

    To check it, run `opencode mcp list`.

=== "LM Studio"

    With LM Studio, the AI model can run on your own computer, so your photos stay there. Choose a
    model that can see pictures and use tools.

    1.  Open the tab "Program" on the right, and click "Install" and "Edit mcp.json".
    2.  Add this to the file:

        ```json
        {
          "mcpServers": {
            "raw-power": {
              "command": "raw-power",
              "args": ["--mcp", "/home/me/Photos/Italy"]
            }
          }
        }
        ```

=== "Others"

    Look for "MCP" in the settings of your agent, and add a local server, which is also called
    "stdio":

    | Setting | Value |
    |---|---|
    | Name | `raw-power` |
    | Command | `raw-power` |
    | Arguments | `--mcp` and `/home/me/Photos/Italy` |

    Many agents use the same file format as Claude Desktop.

!!! tip "On Windows"

    In JSON files, write each `\` of a path twice: `"C:\\Users\\me\\Pictures\\Italy"`.

## Use it

1.  **Close Raw Power.** While it is open, the agent can look at photos, but not change them.
2.  Tell the agent what you want. It knows how to go about it.
3.  Open the folder in Raw Power and check the photos. You can change everything as usual.

Some ideas:

- "Develop all photos in this folder. Keep it natural."
- "Find the best photo of each group, and give it four stars. Reject blurred ones."
- "I like how I edited DSC00412. Give the others from that evening the same mood."
- "Straighten all crooked horizons, and change nothing else."
- "Export all photos with four stars or more for a website, without their location."

!!! tip "Start small"

    Try it with a few photos first, and tell the agent what you like and what not. Looking at
    many photos can also be expensive, or use up the limits of your plan.

Expect a good start, not a finished album. Agents are good at light, crooked photos and at
finding the best of a series. They are less sure with fine colors.

## What the agent leaves alone

- **Your work.** The agent does not touch photos that you have edited, or ratings that you gave,
  unless you ask for it.
- **Other folders.** It cannot leave the folder from the setup.
- **Your files.** Rejected photos are only hidden, as always. An export never replaces a file.
- **Some tools.** It cannot use layers, the color editor and the perspective, or remove spots.
  What you did with them stays.

Noise reduction uses the method "AI" once you have
[downloaded the network](detail.md#remove-noise) in the app, and "Classic" before.

## Take it back

Tell the agent to "restore" the photos. They get back the edits and ratings from before it changed
them. This still works days later. What you have changed since then stays as it is.

If it does not work, see [Troubleshooting](../reference/troubleshooting.md#the-ai-agent-does-not-work).
