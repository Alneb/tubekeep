# Credits

What tubekeep took from other projects, and how.

| From | Licence | What | How |
|---|---|---|---|
| [TubeArchivist](https://github.com/tubearchivist/tubearchivist) | GPL-3.0 | yt-dlp use, the queue, the subscription scan and the refresh schedule, read from its source | the behaviour followed and its numbers kept; the code is tubekeep's own |
| [TubeArchivist's browser extension](https://github.com/tubearchivist/browser-extension) | GPL-3.0 | where the buttons go on YouTube: beside the channel's Subscribe (a video's page, a channel's header), and on thumbnails on hover; its list of YouTube's selectors | the design followed in `extension/content.js`, written anew (one floating thumbnail button instead of one per thumbnail) |
| [Figtree](https://github.com/erikdkennedy/figtree) | OFL-1.1 | the text font of the web app and the Android app | bundled in `web/src/fonts/` with its licence, and in `android/app/src/main/res/font/` |
| [Hanken Grotesk](https://github.com/marcologous/hanken-grotesk) | OFL-1.1 | the title font of the web app and the Android app | bundled in `web/src/fonts/` with its licence, and in `android/app/src/main/res/font/` |
