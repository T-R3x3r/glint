// Takes a picture of the coffee window of desk.html without the rest of the desktop:
// node window.cjs <playwright folder> <picture>
const path = require("path"), { chromium } = require(process.argv[2]);
(async () => {
  const b = await chromium.launch(), p = await b.newPage({ viewport: { width: 1920, height: 1080 }, deviceScaleFactor: 1.5 });
  await p.goto("file:///" + path.resolve(__dirname, "desk.html").replaceAll("\\", "/"));
  await p.addStyleTag({ content: ".chat{display:none}.win{border-radius:0!important;box-shadow:none!important;height:716px!important}" });
  await p.locator(".win").first().screenshot({ path: process.argv[3] });
  await b.close();
})();
