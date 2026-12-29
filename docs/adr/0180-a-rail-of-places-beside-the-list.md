# 0180. A rail of places beside the list

Status: Proposed. Date: 2026-12-29. Amends 0112 (one sidebar).

## Context

ADR 0112 removed the fixed rail (0.43.0). Since then the sidebar took Now, Plan, Notes, Documents,
the person's sections and plugins, the app's views and the profile. They were rows over and under
the agents, so the agents list got what was left, and hiding the sidebar hid what waits.
The owner asked (2026-12-29) for a double sidebar for those places.

## Decision

| Part | Decision |
|---|---|
| Rail | 52 px at the left: Chats, Now (with its count), Plan, Notes, a divider, sections and plugins, the app's `nav` views, the person |
| Source | The view registry and what the person keeps (`kept.js`). No second list. A new plugin appears by itself |
| List | The sidebar's content without what the rail holds: the agents, and kept notes and files. It stays on every view |
| Documents | Listed nowhere: the palette and links open it |
| Notes | Their list stays in the page. Moving it means reworking the view's navigation on a narrow window |
| Hidden | ⌘B and the grip hide the list. The rail stays, so Now is one press away |
| Narrow window | The drawer holds the rail and the list |
| Short window | What does not fit goes behind More, from the last section up. Chats, the app's views and the person stay |
| Materials | An app sets `--rail-bg` and `--panel-bg` for its own window |

## Alternatives

| Option | Result |
|---|---|
| Keep the rows | No room for the agents as places grow |
| Hide the rail with the list | What waits is out of sight again |
| A rail with a different list for each place | Now and Plan have no list to show |

## Consequences

- The window is 52 px wider at the left for the same list width.
- Sections share one glyph, so the rail shows the first letter of each name.
- The iPhone app keeps its own navigation.
