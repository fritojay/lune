I built Lune because I wanted the same music player on Linux, Mac, and Windows.
The players on each platform never had quite all the features I wanted, in quite the way I wanted them.
They either felt too minimal or too bloated.

Lune focuses only on playing music. It never edits tags or touches your files.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dark-track.png" />
  <img width="1440" alt="Lune showing albums, the queue, and the player" src="docs/screenshots/light-track.png" />
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dark.png" />
  <img width="1440" alt="Lune showing albums, the queue, and the player" src="docs/screenshots/light.png" />
</picture>

## My inspirations for this project

* MusicBee
* Google Play Music
* Apple Music
* Foobar2k

## Features

* Runs on Linux, macOS, and Windows
* Plays MP3, FLAC, AAC/M4A, ALAC, Ogg Vorbis, WAV, and AIFF
* Gapless playback
* ReplayGain, with track gain, album gain, or album gain unless shuffled
* Browse by album artist, artist, album, year, genre, file type, recently added, or recently played
* Albums as a grid or a list
* Search across your library, or by field: `artist:"the strokes" genre:rock file_type:flac year:2001-2006` (also `title:`, `album:`, and `album_artist:`)
* A queue with play next, shuffle, and repeat
* Playlists, with M3U import and export
* Media keys and the system's Now Playing controls
* Watches your library folders and picks up changes automatically
* Read-only: your music files are never modified
* Follows your system's light or dark mode, or stays light or dark
* Uses your system's font, or any other you have installed
