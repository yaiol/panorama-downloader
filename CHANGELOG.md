# Changelog

## 1.0.2 — 2026-12-26

- Search results start unticked, so you pick the ones to add; "Select none" unticks them all
- Each search result has its own button to add it to the list, which shows a tick once it is there
- New header button to remove every panorama from the list; rows of a running download stay
- Settings > General exports settings and the download list to a file and imports them back
- The download options are more compact, without their "Options" title, and the folder drop-down is now called "Destination"
- The repository carries the MIT licence

## 1.0.1 — 2026-11-30

- Add destinations: named download folders, each with its own file name pattern, edited in Settings > Destinations and picked from a list in the download panel; the folder and file name already set become the first destination
- Click a token to put it into the file name pattern at the cursor, with an example of the resulting path
- Add "Pick Destination…" to download into another folder for the current session without saving it
- Add an optional sub-folder per city to a destination; the city is looked up with Photon (OpenStreetMap data), which receives the picture's position
- Move Google sign-in to a button at the right of the header, on every view, showing the account's picture once signed in
- Close the sign-in window by itself once the account is signed in
- Fix Sign out leaving the Google session in place
- Double-click a point on the Map view to zoom straight to it
- Remember the search density between launches
- Warn in the Windows installer when the app is open, so a silent install no longer reports success while keeping the old version
- Expand the README

## 1.0.0 — 2026-11-28

- Initial release
