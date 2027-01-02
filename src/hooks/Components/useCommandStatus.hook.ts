import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';

interface CommandStatus {
    active: boolean;
    last_command_time: number;
    source: string;
    nickname: string;
}

const inactive: CommandStatus = { active: false, last_command_time: 0, source: 'none', nickname: '' };

export function useCommandStatus(command: 'get_record_status' | 'get_replay_status' | 'get_evaluate_status', pollInterval: number, enabled: boolean) {
    const [status, setStatus] = useState<CommandStatus | null>(null);
    const [error, setError] = useState<string | null>(null);

    // Drop the previous session before a disabled poller can be re-enabled.
    if (!enabled && (status !== inactive || error !== null)) {
        setStatus(inactive);
        setError(null);
    }

    useEffect(() => {
        if (!enabled) return;
        let disposed = false;
        const poll = async () => {
            try {
                const next = await invoke<CommandStatus>(command);
                if (disposed) return;
                setStatus(next);
                setError(null);
            } catch (err) {
                if (disposed) return;
                console.error(`Failed to invoke ${command}:`, err);
                setStatus(inactive);
                setError(err instanceof Error ? err.message : 'Unknown error');
            }
        };
        void poll();
        const timer = setInterval(poll, pollInterval);
        return () => {
            disposed = true;
            clearInterval(timer);
        };
    }, [command, pollInterval, enabled]);

    return {
        status,
        isLoading: status === null,
        error,
        isActive: status?.active ?? false,
        source: status?.source ?? 'none',
        nickname: status?.nickname ?? '',
    };
}
