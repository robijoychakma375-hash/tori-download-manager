import { chromium } from 'playwright-core';
import { createServer } from 'vite';
import path from 'node:path';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const uiRoot = path.resolve(__dirname, '..');
const outDir = path.resolve(uiRoot, '..', 'docs', 'design', 'screenshots', 'gate38_4');

fs.mkdirSync(outDir, { recursive: true });

async function run() {
  console.log('[QA] Starting Vite dev server...');
  const server = await createServer({
    root: uiRoot,
    server: { port: 5179, host: '127.0.0.1' },
    logLevel: 'warn',
  });
  await server.listen();
  const address = server.httpServer.address();
  const port = typeof address === 'object' && address ? address.port : 5179;
  const baseUrl = `http://127.0.0.1:${port}`;
  console.log(`[QA] Vite dev server listening at ${baseUrl}`);

  const chromePath = 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
  console.log(`[QA] Launching Chrome from ${chromePath}...`);
  const browser = await chromium.launch({
    executablePath: chromePath,
    headless: true,
  });

  const scenes = [
    { name: '01_empty_dark.png', query: 'qa_scene=empty&theme=dark', width: 1024, height: 768 },
    { name: '02_detecting_dark.png', query: 'qa_scene=detecting&theme=dark', width: 1024, height: 768 },
    { name: '03_single_video_dark.png', query: 'qa_scene=single_video&theme=dark', width: 1024, height: 768 },
    { name: '04_video_quality_picker_dark.png', query: 'qa_scene=single_video&theme=dark', width: 1024, height: 768 },
    { name: '05_audio_only_flac_dark.png', query: 'qa_scene=audio_only_flac&theme=dark', width: 1024, height: 768 },
    { name: '06_mix_radio_dark.png', query: 'qa_scene=mix_radio&theme=dark', width: 1024, height: 768 },
    { name: '07_playlist_dark.png', query: 'qa_scene=playlist&theme=dark', width: 1024, height: 768 },
    { name: '08_direct_file_dark.png', query: 'qa_scene=direct_file&theme=dark', width: 1024, height: 768 },
    { name: '09_invalid_url_dark.png', query: 'qa_scene=invalid_url&theme=dark', width: 1024, height: 768 },
    { name: '10_discovery_error_dark.png', query: 'qa_scene=discovery_error&theme=dark', width: 1024, height: 768 },
    { name: '11_small_window_800x540.png', query: 'qa_scene=single_video&theme=dark', width: 800, height: 540 },
    { name: '12_theme_dark.png', query: 'qa_scene=single_video&theme=dark', width: 1024, height: 768 },
    { name: '13_theme_light.png', query: 'qa_scene=single_video&theme=light', width: 1024, height: 768 },
    { name: '14_queue_scheduling_dark.png', query: 'qa_scene=queue_scheduling&theme=dark', width: 1024, height: 768 },
    { name: '15_unsupported_runtime_gated_dark.png', query: 'qa_scene=single_video&theme=dark', width: 1024, height: 768 },
  ];

  try {
    for (const sc of scenes) {
      console.log(`[QA] Capturing ${sc.name} (${sc.width}x${sc.height})...`);
      const context = await browser.newContext({
        viewport: { width: sc.width, height: sc.height },
        colorScheme: sc.query.includes('theme=light') ? 'light' : 'dark',
      });
      const page = await context.newPage();
      await page.goto(`${baseUrl}/?${sc.query}`, { waitUntil: 'networkidle' });

      // Wait for dialog or content to mount
      await page.waitForSelector('dialog.addv2-dialog');
      await page.waitForTimeout(400); // Allow smooth CSS transitions and SVG rasterization

      const savePath = path.join(outDir, sc.name);
      await page.screenshot({ path: savePath, fullPage: false });
      console.log(`[QA] Saved: ${savePath} (${fs.statSync(savePath).size} bytes)`);
      await context.close();
    }
    console.log('[QA] All 15 visual QA screenshots captured successfully!');
  } finally {
    await browser.close();
    await server.close();
  }
}

run().catch((err) => {
  console.error('[QA] Error capturing screenshots:', err);
  process.exit(1);
});
