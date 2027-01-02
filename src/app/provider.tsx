'use client';

import { AreKeysEqual, localStoragePersistor, queryClient } from '@/hooks/default';
import type { DehydrateOptions, QueryKey } from '@tanstack/react-query';
import { PersistQueryClientProvider } from '@tanstack/react-query-persist-client';
import React from 'react';
import { sensitiveQueryKeys } from './scrub-legacy-cache';
import { primeDesktopEnvironmentSettings } from '@/environments/environment';
import { SELECTED_ROBOT_KEY } from '@/hooks/Robot/selected-robot.hook';
import { SELECTED_MODEL_KEY } from '@/hooks/AI/selected-model.hook';
import { AUTH_SESSION_KEY } from '@/hooks/Auth/auth-session.hook';

const persistQueries: QueryKey[] = [
    SELECTED_ROBOT_KEY,
    SELECTED_MODEL_KEY,
    AUTH_SESSION_KEY,
];
const dehydrateOptions: DehydrateOptions = {
    shouldDehydrateQuery: ({ queryKey }) => {
        for (const key of persistQueries) {
            if (AreKeysEqual(queryKey, key)) return true;
        }
        return false;
    },
};
const persistOptions = {
    persister: localStoragePersistor,
    hydrateOptions: {},
    dehydrateOptions: dehydrateOptions,
};

export default function Provider({ children }: { children: React.ReactNode }) {
    React.useEffect(() => {
        for (const key of sensitiveQueryKeys) {
            queryClient.removeQueries({ queryKey: key, exact: true });
        }
        void primeDesktopEnvironmentSettings().catch(error => {
            console.warn("Desktop environment settings could not be loaded:", error);
        });
    }, []);

    return (
        <PersistQueryClientProvider client={queryClient} persistOptions={persistOptions}>
            {children}
        </PersistQueryClientProvider>
    );
}
