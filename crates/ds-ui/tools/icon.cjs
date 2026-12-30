// Run with Node and @resvg/resvg-js to regenerate the two shipped assets.
const { Resvg } = require('@resvg/resvg-js');
const fs = require('node:fs');
const path = require('node:path');
const root = path.join(__dirname, '../assets');
const svg = fs.readFileSync(path.join(root, 'bridge.svg'));
const sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256];
const header = Buffer.alloc(6 + sizes.length * 16);
header.writeUInt16LE(1, 2);
header.writeUInt16LE(sizes.length, 4);
let offset = header.length;
const images = sizes.map((width, index) => {
  const png = new Resvg(svg, {fitTo:{mode:'width', value:width}}).render().asPng();
  const i = 6 + index * 16;
  header[i] = header[i+1] = width % 256;
  header.writeUInt16LE(1, i + 4);
  header.writeUInt16LE(32, i + 6);
  header.writeUInt32LE(png.length, i + 8);
  header.writeUInt32LE(offset, i + 12);
  offset += png.length;
  return png;
});
fs.writeFileSync(path.join(root,'bridge.png'),images.at(-1));
fs.writeFileSync(path.join(root,'bridge.ico'),Buffer.concat([header,...images]));
