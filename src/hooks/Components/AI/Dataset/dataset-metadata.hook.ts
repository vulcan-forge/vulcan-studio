import type { DatasetMetadata, EpisodeMetadata } from '@/types/Module/Dataset/dataset-metadata';
import { invoke } from '@tauri-apps/api/core';
import { useQuery } from '@tanstack/react-query';

export const BASE_DATASET_METADATA_KEY = 'dataset-metadata';

export const useGetDatasetMetadata = (nickname: string, dataset: string) => {
    return useQuery({
        queryKey: [BASE_DATASET_METADATA_KEY, nickname, dataset],
        queryFn: async () => {
            if (!nickname || !dataset) return null;
            return await invoke<DatasetMetadata>('get_dataset_metadata', { nickname, dataset });
        },
    });
};

export const useGetEpisodeMetadata = (datasetPath: string | null, episodeIndex: number) => {
    const { data, isLoading, error } = useQuery({
        queryKey: ['episode-metadata', datasetPath, episodeIndex],
        queryFn: () => invoke<EpisodeMetadata>('get_episode_metadata', { datasetPath, episodeIndex }),
        enabled: Boolean(datasetPath),
        networkMode: 'always',
        retry: false,
        refetchOnWindowFocus: false,
        gcTime: 0,
    });
    return {
        episodeMetadata: data ?? null,
        isLoading,
        error: error instanceof Error ? error.message : error ? 'Failed to load episode metadata' : null,
    };
};
