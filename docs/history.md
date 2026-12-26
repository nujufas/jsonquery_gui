# History

The queries and [tools](tools.md) you ran and the files and web addresses you opened, to open
them again.

The **clock** at the right of the status bar shows the history in a pane at the right of the
window, and hides it. Until you click it, the window is as it always was. As the
[workspace](workspace.md) at the left, the pane folds to a narrow strip (the arrow in its
header), and the arrow of the strip opens it again. In a window under 900 points wide it is
that strip; in one narrower than 1100, the workspace is folded while the history is open.

## What is in it

- **Queries that ran**, each with its language and what it ran on. One with a mistake that
  keeps it from running is not listed. With **Auto-run** on, one that ran as you typed is
  listed once you have left it alone for three seconds, or press **Run**.
- **Tools that ran** (Merge, Format, Diff, Patch, Validate, Create Schema), each with what it
  ran on and how its page was set. A file is remembered by where it is and read again; JSON
  you typed or pasted is remembered itself. One that failed is not listed, nor are the
  differences you moved in a comparison.
- **Files and web addresses that loaded.** Pasted text and the result of a tool are not
  listed. A file that is no longer there is dimmed and says *Not found*.

The newest is first, and each is there once: run a query again and it moves to the top.

The filter looks in the queries, the paths and addresses, and in what a query or a tool ran
on; **Queries**, **Files** and **Tools** show only those.

## Opening something again

- **Click** a row to see all of it under the list, with **Open**, **Run** and **Save…**.
- **Double-click** a row to open it. A query goes in the query box and is not run; a file or
  an address becomes the Source (or, with the page of a tool in front, a file goes there); a
  tool's page is filled and set as it was, in place of what is on it, and is not run.
- **Drag** a row to where it belongs, as from the workspace.
- **Right-click** a row to copy it, to save a query in the workspace, or to take the row out
  of the history.

**In the query box**, `Ctrl+Up` goes back through the queries that ran and `Ctrl+Down` forward
again (`Option` and the arrow on a Mac). What you were typing is not lost: it comes after the
newest one. This works whether or not the pane is shown.

## How much of it there is

The history takes no more than **10 MB**, on disk and in memory: over that, the oldest go
first. **Largest history** in the [Settings](settings.md) window is that size, and the window
says how much is used (so does hovering the line under the pane's title). A tool that ran on
pasted JSON of more than a quarter of it is listed without that JSON. However small they
are, no more than 5,000 queries, 5,000 files and addresses, and 5,000 runs of tools are
listed.

## Remembering it after the app closes

The history is only in memory, and is forgotten when the app closes, unless you tick
**Remember history after closing**, in the **⋮** menu of the pane or in the
[Settings](settings.md) window. It is then also kept in `history.json`, beside
`settings.json` (`~/.jsonquery` unless `JSONQUERY_HOME` names another folder), readable only
by you where the system has file modes. Untick it, and the file is deleted. (If you delete
`settings.json` yourself, delete `history.json` too: the app then neither reads it nor removes it.)

One thing is never written to that file, and is forgotten when the app closes all the
same: a web address with a user name, a password or parameters (anything after a `?` or a
`#`), as that is where keys are. **What you typed or pasted is written as it is**: a query,
and the JSON in the boxes of a tool you ran, so a password in one of them is in the file too.

**Clear history…**, in the same two places, forgets all of it and deletes the file.
