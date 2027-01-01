# Register a user View1 provider

1. Run a session D-Bus service owning `org.example.Notes` and exporting
   `org.neuzot.View1` at `/org/neuzot/View`, or configure session bus activation.
   The manifest accepts no executable or command.
2. Copy [org.example.Notes.json](org.example.Notes.json) to
   `${XDG_DATA_HOME:-$HOME/.local/share}/neuzot/views/`. Use the exact bus
   name as the filename stem. The system reserves `org.neuzot.*` and installed
   system view names across slots.
3. Only if you trust the service with your input, add its grant to the JSON
   array in `${XDG_CONFIG_HOME:-$HOME/.config}/neuzot/views.json`.

   ```json
   [{"bus":"org.example.Notes","name":"notes","private":false}]
   ```

Missing or invalid policy disables all user views. Private views require
`private: true` in both files, revision 1.1 and descriptor methods. A grant
trusts the session bus name, not a particular executable.

Select Notes in Drawer or run `neuzot-view org.example.Notes`. Remove the
grant or the manifest to unmount it on the next visible scan (about 5 seconds).
No Neuzot rebuild is needed.
