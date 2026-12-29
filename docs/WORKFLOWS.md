# Desktop workflow review

## What users can do now

- Start a chat, attach a file or describe an image from the opening screen. The plus menu still offers skills and attachments during a conversation. Select Search to find recent conversations by title. Use the arrow keys to select a result and Enter to open it. Scroll up during a reply to pause following it. Jump to latest resumes following.
- Select Projects below Search to see every project or create one. Send a message from the project home to start a conversation. Projects are local to the account and device, and to the active organization on Helmcode. Verifying the organization requires a connection.
- Attach a ZIP to a message by picking it or dropping it on the window. The assistant gets a directory listing and a temporary copy it can work with using local tools. Attach it again after restarting or switching accounts. Limits are 20 MiB per archive, 1,024 entries and 200 MiB declared expanded size. Encrypted archives and unsafe paths are refused. Direct sharing of a standalone ZIP is outside this flow.
- Open HTML beside the conversation. Expand the page on demand and return to the chat without reloading the site. PDFs, spreadsheets and other documents retain their viewers. The web page must contain its styles and assets. It can offer downloads and play inline media, including on shared links after the corresponding server update. In Desktop, select Save and choose a new file name in the system dialog. Embedded downloads are limited to 20 MiB. Only open downloaded files you trust.
- If image creation fails, review the description in the original conversation before sending again. A timeout does not prove that the server discarded the original request. The app does not automatically resubmit it.
- Edit your own shared skill. If the linked local copy is missing, the editor retrieves the latest submission. A pending version stays separate from the approved version used by teammates.

## Finding and reusing results

- Enter project instructions when creating the project or edit them from its home page. Changes apply to the next message in each project conversation.
- Advanced options lets you choose a working folder. Otherwise the app creates a new directory under `~/Helmcode/Proyectos`. The Files panel copies selected or dropped files into that folder. Attach a file inside the message box to use it only in that message. The assistant uses folder tools to read project documents on demand.
- Removing an attachment from the list keeps its copy on disk. Changing folders clears the list after confirmation, keeps the old folder intact and refreshes the available project plugins. Open Plugins in a project for its catalog. Use Add custom plugin to create or import into this project, or Installed to review changes before enabling them.
- Use Move to project in the conversation menu to move an existing chat from Recents. Open the same conversation from its project. Select the project name in the chat to return to its conversations. Deleting a project keeps the conversations and original files.
- Gallery combines the current profile’s generated file and image references with the device’s video library. Search by result or conversation name or filter by type. Files reopen with their original chat and use the same permission checks as the preview. Videos open in the editor.
- Choose whether a video change applies to the whole project or a specific scene. Complete the request in chat. Queued requests retain the target. Use the export check to repair layout problems.
- Check the active organization in the account menu when the service provides it. To switch accounts, sign out and choose the provider on the next sign-in.
- Attach a file from the plus menu for a one-off task. Select a working folder for ongoing work. Advanced options in Working folders cover command execution and whole-computer access. Automatic mode follows the existing permission rules and keeps explicit confirmation for sensitive actions.
- Review who can open a shared copy and when the link expires. Further edits require sharing a new copy. A skill’s pending version and the version available to others are shown separately.
- Use Report a problem on an image or update failure. Select a screenshot to inspect it before sending. The form does not automatically attach chat content.

## Release checks that require the installed app

1. On Windows and macOS, attach a 28-entry kit, build an offline page near 5.5 MB and confirm the assembled document opens. Check the last section, styling, video playback and downloaded ZIP hash. Confirm that cancelling leaves no file, saving uses the selected destination, and choosing an existing file leaves it intact. Toggle between full and split views while preserving page state. Confirm a PDF still uses the document viewer.
2. On Windows, use a task involving PowerShell variables. Verify the assistant uses a script file, reports the result in the user's language and leaves out intermediate paths.
3. With test accounts on both platforms, edit four and then five images with a marked region. Check the output lands in the intended chat. Repeat while reading an earlier message.
4. With test organization members, share a skill with one and then two people. Confirm visibility after sync, edit an attachment and confirm that re-sharing updates the same row. Verify an unrelated account cannot see the shared skill or project conversations.
