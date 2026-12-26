import { render, screen } from '@testing-library/react';

import { BitrateGraph } from './bitrate-graph';

describe('BitrateGraph', () => {
  it('exposes the current and peak bitrate to assistive technology', () => {
    const { container } = render(
      <BitrateGraph
        direction="Upload"
        current={12_000_000}
        samples={[
          { bitrate: 8_000_000, sampledAt: 1_000 },
          { bitrate: 15_000_000, sampledAt: 16_000 },
          { bitrate: 12_000_000, sampledAt: 31_000 },
        ]}
      />,
    );

    expect(screen.getByRole('img', {
      name: 'Upload bitrate over the last 30 seconds. Current 12.0 Mbps; peak 15.0 Mbps.',
    })).toBeVisible();
    expect(container.querySelector('polyline')).toHaveAttribute('points', '0.0,43.2 160.0,18.0 320.0,28.8');
    expect(screen.getByText('30s ago')).toBeVisible();
    expect(screen.getByText('Now')).toBeVisible();
  });

  it('claims no rate before one is measured', () => {
    render(<BitrateGraph direction="Download" current={undefined} samples={[]} />);

    expect(screen.getByRole('img')).toHaveAccessibleName(
      'Download bitrate over the last 30 seconds. Nothing is measured yet.',
    );
    expect(screen.getByText('—')).toBeVisible();
    expect(screen.queryByText(/bps/iu)).toBeNull();
  });
});
