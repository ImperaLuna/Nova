# The launcher's entry for the `notes` feature, with its icon. The modules
# install it only while the feature is on, so the launcher never lists a
# drawer that isn't there. It runs `nova toggle notes`, which opens the
# drawer on the focused screen, so the launcher needs no code for it.
{ pkgs, nova }:
let
  entry = pkgs.makeDesktopItem {
    name = "nova-notes";
    desktopName = "Notes";
    comment = "Plain text notes, kept as you type";
    exec = "${nova}/bin/nova toggle notes";
    icon = "nova-notes";
    categories = [ "Utility" ];
    keywords = [
      "note"
      "notepad"
      "text"
    ];
    startupNotify = false;
  };
in
pkgs.runCommand "nova-notes-entry" { } ''
  install -Dm644 -t $out/share/applications ${entry}/share/applications/*.desktop
  install -Dm644 ${../../features/notes/icon.svg} $out/share/icons/hicolor/scalable/apps/nova-notes.svg
''
