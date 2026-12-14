# WacOS Calendar

## Google Calendar

In Calendar, choose **Connect Google Calendar** in the sidebar or press
**Ctrl+G**. Select your account and grant access in your browser. When you
return to the app, select the calendars you want to see in the sidebar.

Use **Calendar for new events** to choose where new events go. With a Google
calendar selected, **+** opens the event editor with fields for the title,
start, end, all-day status, and notes. Double-click an event to edit it. Use
the context menu or press **Delete** to delete it.

Calendar respects your account permissions. Edits and deletions in a
recurring series apply to the selected occurrence.

Saving sends changes to Google. Events created or updated outside WacOS appear
the next time the displayed date range syncs. Use **Sync now** to refresh
manually. Each installation can connect one account and display multiple
calendars from that account.

**Disconnect this device** removes the app's sign-in session. To also
revoke access on Google's side, visit [Google Account connections](https://myaccount.google.com/connections).
Windows DPAPI protects the refresh token for the current Windows user.

## OAuth setup

To distribute Calendar with built-in sign-in, enable the **Google Calendar API**
in the WacOS Google Cloud project and register a **Desktop app** OAuth client.
Configure the consent screen with the `calendar.events` and
`calendar.calendarlist.readonly` scopes. Set `WACOS_GOOGLE_CLIENT_ID` and
`WACOS_GOOGLE_CLIENT_SECRET` in the build environment to supply the client ID
and secret. Development binaries also accept these variables at runtime.
[OAuth for installed apps](https://developers.google.com/identity/protocols/oauth2/native-app) ·
[Calendar API scopes](https://developers.google.com/workspace/calendar/api/auth)

To test a build without embedded client settings, download the desktop client
JSON from Google Cloud. Press **Ctrl+Shift+G** or right-click the connect
button, choose **Configure OAuth client**, and select the file. If the consent
screen is in testing mode, add the account you will use to the test user list.
Keep the JSON outside the repository.

On Windows, run `cargo test --locked -p wacos-calendario` from `rust-teste`
to verify the OAuth callback, sync with mock responses, and protected storage.
