'use client';

import { useEffect } from 'react';
import type { QueryKey } from '@tanstack/react-query';

const REACT_QUERY_STORAGE_KEY = 'REACT_QUERY_OFFLINE_CACHE';
export const sensitiveQueryKeys: QueryKey[] = [['access-point', 'password'], ['access-point', 'ssid']];

const scrubSensitivePersistedQueries = () => {
    if (typeof window === 'undefined') return;

    try {
        const raw = window.localStorage.getItem(REACT_QUERY_STORAGE_KEY);
        if (!raw) return;

        const parsed = JSON.parse(raw) as {
            clientState?: { queries?: Array<{ queryKey?: QueryKey }> };
        };

        const queries = parsed?.clientState?.queries;
        if (!Array.isArray(queries)) return;

        const filtered = queries.filter(
            (query) => !sensitiveQueryKeys.some((key) => query?.queryKey?.length === key.length && key.every((part, index) => query.queryKey?.[index] === part))
        );

        if (filtered.length !== queries.length) {
            parsed.clientState!.queries = filtered;
            window.localStorage.setItem(REACT_QUERY_STORAGE_KEY, JSON.stringify(parsed));
        }
    } catch {
        // Best-effort scrub only; ignore malformed cache payloads.
    }
};

// Run on every entry route, including the standalone workspace and simulator.
export function ScrubLegacyCache() {
    useEffect(scrubSensitivePersistedQueries, []);
    return null;
}
