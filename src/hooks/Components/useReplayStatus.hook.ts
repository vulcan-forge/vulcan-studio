import { useCommandStatus } from './useCommandStatus.hook';

export const useReplayStatus = (pollInterval = 2000, enabled = true) => {
    const { status, ...details } = useCommandStatus('get_replay_status', pollInterval, enabled);
    return { replayStatus: status, ...details };
};
