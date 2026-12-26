import { render, screen } from '@testing-library/react';

import { StatRows } from './room-stats';

describe('StatRows', () => {
  it('sets only measured numbers in the typeface for numbers', () => {
    render(<StatRows rows={[['Bitrate', '2.4 Mbps'], ['Connection', 'Direct'], ['Video codec', 'AV1']]} />);

    expect(screen.getByText('2.4 Mbps')).toHaveClass('stat-rows__number');
    expect(screen.getByText('Direct')).not.toHaveClass('stat-rows__number');
    expect(screen.getByText('AV1')).not.toHaveClass('stat-rows__number');
  });

  it('shows a dash for what is not known yet', () => {
    render(<StatRows rows={[['Round trip', null]]} />);

    expect(screen.getByRole('definition')).toHaveTextContent('—');
  });
});
