import { useCommandStatus } from './useCommandStatus.hook';

export const useEvaluateStatus = (pollInterval = 2000, enabled = true) => {
    const { status, ...details } = useCommandStatus('get_evaluate_status', pollInterval, enabled);
    return { evaluateStatus: status, ...details };
};
