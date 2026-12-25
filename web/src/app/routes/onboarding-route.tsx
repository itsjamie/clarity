import { useCallback } from 'react';
import { useNavigate } from 'react-router-dom';
import { FirstRun } from '@/features/shell/components/first-run';

export function OnboardingRoute() {
  const navigate = useNavigate();
  return <FirstRun onDone={useCallback(() => { void navigate('/', { replace: true }); }, [navigate])} />;
}
