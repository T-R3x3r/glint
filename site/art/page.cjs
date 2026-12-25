// Takes pictures of a local page: node page.cjs <playwright folder> <page> <scale> <width> <picture> [<CSS selector> <picture> ...]
// Without a selector, the picture shows the complete page. Selectors give one picture each.
const path = require("path"), { chromium } = require(process.argv[2]);
(async () => {
  const [page, scale, width, ...rest] = process.argv.slice(3);
  const b = await chromium.launch(), p = await b.newPage({ viewport: { width: +width, height: 660 }, deviceScaleFactor: +scale });
  await p.goto("file:///" + path.resolve(__dirname, page).replaceAll("\\", "/"));
  await p.waitForTimeout(400);
  if (rest.length === 1) await p.screenshot({ path: rest[0], fullPage: true });
  else {
    await p.addStyleTag({ content: ".k, .ch { border-color: transparent !important; }" });
    for (let i = 0; i < rest.length; i += 2) {
      await p.locator(rest[i]).first().screenshot({ path: rest[i + 1], omitBackground: true });
      // The chat covers a part of the chart.
      if (rest[i] === ".chat") await p.evaluate(() => document.querySelector(".chat").remove());
    }
  }
  await b.close();
})();
