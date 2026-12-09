# Azure DevOps

Link Azure DevOps work items (epics, features, stories, bugs, tasks) to a room, so the room shows what it is for and agents can read them. Agents can post progress comments, but only after you approve the text.

## Connect

Open **Integrations** and enter:

| Field | Value |
|---|---|
| Organization | The name in `https://dev.azure.com/<organization>`, or the full URL |
| Project | The project name, exactly as in Azure DevOps |
| Personal access token | Created under *User settings → Personal access tokens*, with only the **Work Items: Read & write** scope and a short expiry |

**Test connection** checks the settings without saving them. The token is stored on the server and never shown again; leave the field empty when editing to keep it.

## Link work items to a room

In the room window, open the **Azure** tab and add work items by ID, with or without their child items (up to 20 links per room). Each link is a snapshot of the item, its description and its descendants. Use **Refresh all** to read them again. Removing a link changes nothing in Azure DevOps.

## Ask your agents

Connecting writes an `atreon-azure` skill that teaches every agent the `atreon azure` commands. Just ask, for example: *"bring the context of story 1234 and its tasks"*. The agent will:

- read the item, its children and comments;
- offer to link the ones the room does not have yet;
- show you any comment before posting it.

You can run the same commands yourself from inside a room:

```sh
atreon azure item 1234 --tree --comments
atreon azure link 1234 --tree
atreon azure show
atreon azure comment 1234 --html '<p>Done: token refresh</p>'
```

## Limitations

- One organization and project per instance.
- Snapshots are not kept in sync; refresh when you need the current state.
- Only comments are written. States, fields and links are never changed.
- Agents run as the same user that owns the token file, so an agent could read the token. Use a token limited to work items, with a short expiry.
