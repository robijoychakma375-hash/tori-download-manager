/**
 * Gate 38.4 Phase 24 — Frontend UI Responsiveness & Memory Retention Benchmarks
 *
 * Measures real React/jsdom render timings for:
 * - Initial modal render
 * - URL classification & metadata preview update
 * - Standard, 150-format, and 1,000-format list handling
 * - Video <-> Audio tab switching
 * - Large-title rendering (512-char untrusted title)
 * - Cancellation responsiveness
 * - Repeated modal open/close lifecycle (20 cycles)
 */

import { describe, expect, it } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { AddDownloadV2 } from '../AddDownloadV2';
import {
  createSyntheticV2IpcClient,
  createSyntheticVideoDiscovery,
} from '../../../test/syntheticV2Fixtures';

describe('Gate 38.4 Phase 24 — UI Responsiveness Benchmarks', () => {
  it('measures render, 150-format, 1000-format, tab switch, long title, cancel, and 20x lifecycle timings', async () => {
    const user = userEvent.setup();
    const metrics: Record<string, number> = {};

    // 1. Initial empty render
    const t0 = performance.now();
    const emptyClient = createSyntheticV2IpcClient({ scenario: 'empty' });
    const r0 = render(
      <AddDownloadV2
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={emptyClient}
        onClose={() => {}}
      />
    );
    metrics.initialRenderMs = Number((performance.now() - t0).toFixed(2));
    r0.unmount();

    // 2. 150-format catalog render + tab switch
    const t150 = performance.now();
    const client150 = createSyntheticV2IpcClient({ scenario: 'single_video', formatCount: 150 });
    const r150 = render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client150}
        onClose={() => {}}
      />
    );
    await screen.findByTestId('video-quality-picker');
    metrics.render150FormatsMs = Number((performance.now() - t150).toFixed(2));

    const tTab = performance.now();
    await user.click(screen.getByRole('tab', { name: /Audio Only/i }));
    await screen.findByTestId('audio-quality-picker');
    metrics.tabSwitchMs = Number((performance.now() - tTab).toFixed(2));
    r150.unmount();

    // 3. 1,000-format catalog render (bounded DOM rendering keeps UI responsive!)
    const t1000 = performance.now();
    const client1000 = createSyntheticV2IpcClient({ scenario: 'single_video', formatCount: 1000 });
    const r1000 = render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client1000}
        onClose={() => {}}
      />
    );
    await screen.findByTestId('video-quality-picker');
    metrics.render1000FormatsMs = Number((performance.now() - t1000).toFixed(2));
    r1000.unmount();

    // 4. Long 512-char title rendering
    const longTitle = 'A'.repeat(512);
    const baseLong = createSyntheticV2IpcClient({ scenario: 'single_video' });
    const longClient = {
      ...baseLong,
      startDiscoveryV2: async (req: { url: string }) =>
        createSyntheticVideoDiscovery({ url: req.url, title: longTitle }),
    };
    const tLong = performance.now();
    const rLong = render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={longClient}
        onClose={() => {}}
      />
    );
    await screen.findByText(longTitle);
    metrics.longTitleRenderMs = Number((performance.now() - tLong).toFixed(2));
    rLong.unmount();

    // 5. Cancellation responsiveness
    const cancelClient = createSyntheticV2IpcClient({ scenario: 'detecting' });
    const rCancel = render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={cancelClient}
        onClose={() => {}}
      />
    );
    const cancelBtn = await screen.findByRole('button', { name: /Cancel Detection/i });
    const tCancel = performance.now();
    await user.click(cancelBtn);
    await waitFor(() => expect(screen.getByText(/Detection was canceled/i)).toBeInTheDocument());
    metrics.cancelResponseMs = Number((performance.now() - tCancel).toFixed(2));
    rCancel.unmount();

    // 6. Repeated open/close lifecycle (20 cycles) — verify no DOM leak or crash
    const tCycle = performance.now();
    for (let i = 0; i < 20; i++) {
      const c = createSyntheticV2IpcClient({ scenario: 'empty' });
      const inst = render(
        <AddDownloadV2
          defaultDir="C:\\TORI-QA-Downloads"
          defaultConnections={8}
          client={c}
          onClose={() => {}}
        />
      );
      inst.unmount();
    }
    metrics.openClose20CyclesMs = Number((performance.now() - tCycle).toFixed(2));

    console.info('GATE38_4_UI_BENCHMARKS_JSON=' + JSON.stringify(metrics));

    expect(metrics.initialRenderMs).toBeLessThan(1000);
    expect(metrics.render1000FormatsMs).toBeLessThan(3000);
    expect(metrics.cancelResponseMs).toBeLessThan(500);
    expect(document.querySelectorAll('dialog').length).toBe(0);
  });
});
