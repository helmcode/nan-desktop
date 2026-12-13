# Desktop workflow review

## What users can do now

- Start a chat, attach a file or describe an image from the opening screen. The plus menu still offers skills and attachments during a conversation. Search recent chats by title. Scroll up during a reply to pause following it. Jump to latest resumes following.
- Open Projects in the sidebar. Create a project and link a chat, a picture from a conversation, a video from the library or another project. Removing a link leaves the original in place. A missing original can be unlinked. Projects are local to the account and device, and to the active organization on Helmcode. Verifying the organization requires a connection. A link does not give the assistant access to another conversation.
- Attach a ZIP to a message by picking it or dropping it on the window. The assistant gets a directory listing and a temporary copy it can work with using local tools. Attach it again after restarting or switching accounts. Limits are 20 MiB per archive, 1,024 entries and 200 MiB declared expanded size. Encrypted archives and unsafe paths are refused. Direct sharing of a standalone ZIP is outside this flow.
- Open HTML across the window. Use Show beside chat to edit with the page still open. PDFs, spreadsheets and other documents retain their viewers. The web page must contain its styles and assets. It can offer downloads and play inline media, including on shared links after the corresponding server update. In Desktop, select Save and choose a new file name in the system dialog. Embedded downloads are limited to 20 MiB. Only open downloaded files you trust.
- If image creation fails, review the description in the original conversation before sending again. A timeout does not prove that the server discarded the original request. The app does not automatically resubmit it.
- Edit your own shared skill. If the linked local copy is missing, the editor retrieves the latest submission. A pending version stays separate from the approved version used by teammates.

## Recommended next steps

These recommendations come from a code and interface review with local fixtures. They still need validation with people using their own workflows.

| Priority | Workflow | Friction and proposed change | How to check it |
| --- | --- | --- | --- |
| First | Sign in and start | People may not know which account to choose. Show who provided access and give a visible way to switch accounts after returning from the browser. | A first-time user signs in and identifies the active organization unaided. |
| First | Work with files | The folder picker can suggest that permanent access is needed for a one-off task. Explain the difference between attaching a copy and granting access to a folder. | A user summarizes a ZIP without granting access to the whole computer. |
| First | Reuse work | Adding a picture currently requires remembering the source chat. Offer Add to project on the image, video and chat menus, with a recent-project list. | Save a picture to an existing project from its original chat in two choices. |
| First | Publish a page | Users need to understand when a shared copy stops tracking edits. Show the audience, expiration and snapshot date together before confirming. | A user shares privately, makes a local edit and knows what the recipient sees. |
| Next | Create images | The aspect selector and technical errors can imply a result the service cannot guarantee. Show the effective aspect ratio when available and distinguish waiting, retrying and quota exhaustion. | After a simulated delay, users can explain whether they should resubmit. |
| Next | Edit video | A failed export can require understanding scene diagnostics. Highlight the affected scene and offer the existing repair action there. | A user repairs and exports without copying an error into chat. |
| Next | Share skills | The label Skills assumes familiarity with the feature. Pair it with a short example of a reusable task and show who can use the current version. | An author can distinguish a private draft, a pending change and the live version. |
| Next | Permissions and browser | Users need to know why control is requested. Show the specific site or folder, intended action and duration before the choice. Keep the existing confirmation requirements. | A user can refuse one action and continue working in the same chat. |
| Next | Settings, updates and feedback | Recovery actions live in several places. Link relevant errors directly to the existing settings pane or feedback form, with a review step for attachments. | A user can report a failed image without sharing a conversation or local paths. |

## Release checks that require the installed app

1. On Windows and macOS, attach a 28-entry kit, build an offline page near 5.5 MB and confirm the assembled document opens. Check the last section, styling, video playback and downloaded ZIP hash. Confirm that cancelling leaves no file, saving uses the selected destination, and choosing an existing file leaves it intact. Toggle between full and split views while preserving page state. Confirm a PDF still uses the document viewer.
2. On Windows, use a task involving PowerShell variables. Verify the assistant uses a script file, reports the result in the user's language and leaves out intermediate paths.
3. With test accounts on both platforms, edit four and then five images with a marked region. Check the output lands in the intended chat. Repeat while reading an earlier message.
4. With test organization members, share a skill with one and then two people. Confirm visibility after sync, edit an attachment and confirm that re-sharing updates the same row. Verify an unrelated account cannot see the shared skill or project links.
