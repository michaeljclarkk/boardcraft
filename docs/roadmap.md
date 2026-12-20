# Product roadmap

These are plans, with no release dates committed. See the [README](../README.md) for what you can use today.

## Control the running desktop app

Build one Boardcraft CLI for people and agents. A command should reach the running desktop
instance and use its current session and permissions. For example, an agent could find a
board item, change its status and report the saved result. The CLI will replace Pal
configuration. We won’t add a separate agent runtime.

## Connect to a device from a board

Add a **Connect** column to parent items and subitems. In the integration wizard,
choose the path to a local RustDesk client that supports outgoing connections.
Selecting **Connect** on a row will pass that row’s device ID to the configured
RustDesk executable through its CLI.

## Connect other tools

| Integration | Planned workflow |
|---|---|
| Slack | Post automatic board status updates to channels and turn messages into items. |
| Microsoft Teams | Embed full Boardcraft boards in channels and send task notifications. |
| Gmail and Outlook | Turn incoming mail into tasks and email updates when a status changes. |
| Google Calendar | Sync due dates and timelines to team calendars. |
| Google Drive and OneDrive | Attach cloud files to items and create project folders automatically. |
| Jira | Sync engineering issues and roadmap items in both directions. |
| GitHub | Link pull requests, commits and issues to items and update release progress automatically. |
| Salesforce and HubSpot | Send leads, contacts and closed deals to delivery or onboarding boards. |
| Zendesk | Escalate support tickets to product or operations boards. |
| Zapier and Make | Build multi-step workflows with services such as DocuSign, Xero and Shopify. |

## Release priorities

Verify [clean builds and live edits](testing.md), rehearse [database recovery](database.md)
and complete the [distribution notices](dependencies.md#licences-and-attribution).
Account-wide Trash and Archive remain unscheduled. Recovery currently works within a board.
Live Monday API import and sync are outside scope.
