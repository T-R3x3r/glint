# The website

The pages at https://glint.simonwagenfuehrer.com: the start page (`index.html`) and the list of all
features (`features.html`). They have only files, no build step and no code on the server.

| Folder | Content |
| --- | --- |
| `public` | The files that the server sends |
| `art` | The sources of the pictures and of the video, and the scripts that make them |

The text follows the [Microsoft Writing Style Guide](https://learn.microsoft.com/en-us/style-guide/top-10-tips-style-voice):
short sentences, a verb first, contractions, no jokes, and no chains of three things.

Look at it on your computer, and publish it to Cloudflare (needs a sign-in with `wrangler login`):

```
cd site
npx wrangler dev
npx wrangler deploy
```

The pictures show the real app on a synthetic desktop:

1. Render `art/glass.html?dark=1&x=57&y=97&size=1720&n=15` to `art/wallpaper.png` with 2880 × 1620
   pixels, and `art/desk.html` to `desk.png` with the same size.
2. `art/pictures.sh` starts the app and takes the pictures of the start page. `art/features.sh` takes
   those of the features page, and needs about 17 minutes.
3. `art/demo.cjs` renders `art/demo.html` as a Studio recording. Put it in a history entry of the app
   and export it with the video editor. Then make the file smaller:
   `ffmpeg -i export.mp4 -an -vf scale=1920:1080:flags=lanczos,format=yuv420p -c:v libx264 -preset veryslow -crf 25 -movflags +faststart public/img/recording.mp4`
4. `art/convert.py` makes the WebP files, and `art/icons.mjs` makes `public/icons.svg`.
   `public/social.jpg` is a picture of `art/social.html`.

When the app gets a new feature, add a row to its section in `public/features.html`. The attribute
`data-also` has other words that the search must find.

The icons are the [Fluent UI System Icons](https://github.com/microsoft/fluentui-system-icons) from
Microsoft under the MIT license. The mark of GitHub is from [Octicons](https://github.com/primer/octicons)
and is only for links to GitHub. The font for computers without Segoe UI is
[Selawik](https://github.com/microsoft/Selawik) under the SIL Open Font License, see
`public/font/LICENSE.txt`.
