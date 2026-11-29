// 把 Vite 产出的 JS/CSS 内联进 index.html，绕开 Tauri custom protocol 的 /assets 路由。
const fs = require('fs');
const path = require('path');
const dir = path.join(__dirname, 'dist');
let html = fs.readFileSync(path.join(dir, 'index.html'), 'utf8');
html = html.replace(/<script[^>]*src="\/?assets\/([^"]+\.js)"[^>]*><\/script>/g, (_, file) => {
  const js = fs.readFileSync(path.join(dir, 'assets', file), 'utf8').replace(/<\/script>/gi, '<\/script>');
  return `<script type="module">${js}</script>`;
});
html = html.replace(/<link[^>]*href="\/?assets\/([^"]+\.css)"[^>]*>/g, (_, file) => {
  const css = fs.readFileSync(path.join(dir, 'assets', file), 'utf8');
  return `<style>${css}</style>`;
});
fs.writeFileSync(path.join(dir, 'index.html'), html);
console.log('inlined assets into dist/index.html', html.length, 'bytes');
