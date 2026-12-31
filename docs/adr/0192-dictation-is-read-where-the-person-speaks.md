# 0192. Dictation is read where the person speaks

Status: Accepted. Date: 2026-12-31. Amends 0070 and 0105 (which computer reads a recording).

## Context

The audio went to the computer that holds the chat. That computer needed the speech model, and a
slow or sleeping one made the microphone slow or unusable. Changing chat lost the recording.

## Decision

| Part | Decision |
|---|---|
| Route | The ARK that serves the page reads the audio. It never goes on to another computer. The page asks through `api.dictate`; `chatView` apps get it too |
| Where | Desktop: this computer. A hosted ARK that serves a page: that host, which keeps none of it after the answer. iPhone: the phone, always on device |
| Draft | A recording belongs to the draft it started in. Leaving that draft stops the microphone, and the words are added there. Nothing is sent. Apps pass `draft` to `chatView` and call `leaveDraft()` |
| Older clients | ARK 0.90 and older send a chat's audio to its computer. The six calls stay accepted from a signed-in Desktop |
| Never | A browser speech service or a vendor |

## Consequences

- A slow computer reads its own recordings although the chat's computer may be faster.
- The speech model downloads on the computer that reads, on first use, even if the chat's has it.
- `ark ui` has no engine: it says dictation is not included, also for a chat on a Desktop.
- A Desktop window that shows another computer's page is served there, so audio goes there.
  Changing that lets a remote page call this computer's engine: it needs the owner's yes.
