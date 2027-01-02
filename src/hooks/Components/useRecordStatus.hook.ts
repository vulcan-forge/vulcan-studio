import { useCommandStatus } from './useCommandStatus.hook';

export const useRecordStatus = (pollInterval = 2000, enabled = true) => {
    const { status, ...details } = useCommandStatus('get_record_status', pollInterval, enabled);
    return { recordStatus: status, ...details };
};
