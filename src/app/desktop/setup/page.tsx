'use client';

import studioMark from '@/studio-mark';
import { useEffect, useRef } from 'react';
import Image from 'next/image';
import { Spinner } from '@/components/Elements/Spinner';
import { LinkButton } from '@/components/Elements/Link/LinkButton';
import { useDesktopAppInstallProgress, useDesktopAppUpdateStatus } from '@/hooks/System/desktop-app-update.hook';
import { installAvailableDesktopUpdate } from '@/utils/updater/updater';
import { FaArrowRight, FaCheckCircle, FaCloudDownloadAlt, FaExclamationTriangle } from 'react-icons/fa';

export default function SetupPage() {
    const {
        data: desktopAppUpdateStatus,
        refetch: refetchDesktopAppUpdateStatus,
        isLoading: isLoadingDesktopAppStatus,
    } = useDesktopAppUpdateStatus();
    const appInstallProgress = useDesktopAppInstallProgress();

    const installAppUpdate = async () => {
        const targetVersion = desktopAppUpdateStatus?.targetVersion ?? null;
        if (!targetVersion || appInstallProgress.running) return;

        try {
            await installAvailableDesktopUpdate({ expectedVersion: targetVersion });
        } finally {
            await refetchDesktopAppUpdateStatus();
        }
    };

    const appCurrent = desktopAppUpdateStatus?.currentVersion ?? 'unknown';
    const appAvailable = desktopAppUpdateStatus?.targetVersion ?? 'unknown';
    const appError = desktopAppUpdateStatus?.error?.trim() || null;
    const appOutdated = Boolean(desktopAppUpdateStatus?.updateAvailable && desktopAppUpdateStatus?.targetVersion);
    const appStatusMessage = isLoadingDesktopAppStatus
        ? 'Checking for a desktop app update...'
        : appError
          ? 'The desktop update check could not be completed.'
          : appOutdated
            ? `Version ${appAvailable} is ready to install.`
            : 'Your desktop app is up to date.';
    const setupIsCurrent = !appInstallProgress.running && !isLoadingDesktopAppStatus && !appError && !appOutdated;

    return (
        <div className="min-h-screen w-full overflow-y-auto bg-[radial-gradient(circle_at_top_left,rgba(250,204,21,0.13),transparent_28%),radial-gradient(circle_at_top_right,rgba(249,115,22,0.16),transparent_32%),linear-gradient(135deg,#0f172a,#1e293b_48%,#0f172a)] text-white">
            <main className="mx-auto w-full max-w-5xl px-5 py-6 sm:px-8 sm:py-10">
                <div className="overflow-hidden rounded-3xl border border-slate-700/80 bg-slate-900/80 shadow-2xl shadow-black/30 backdrop-blur-xl">
                    <div className="p-5 sm:p-8">
                    <header className="flex flex-wrap items-center justify-between gap-4">
                        <div className="flex items-center gap-4">
                            <div className="rounded-2xl border border-slate-700 bg-slate-950/50 p-2.5">
                                    <Image
                                        src={studioMark}
                                        alt="Vulcan Studio"
                                        width={48}
                                        height={48}
                                        className="drop-shadow-logo"
                                    />
                            </div>
                            <div>
                                <h1 className="text-2xl font-semibold tracking-tight text-white sm:text-3xl">
                                    Updates
                                </h1>
                                <p className="mt-1 text-sm text-slate-300">
                                    Keep Vulcan Studio up to date.
                                </p>
                            </div>
                        </div>
                        <LinkButton
                            href="/desktop/"
                            className="cursor-pointer rounded-xl border border-slate-600/80 bg-slate-950/30 px-4 py-2.5 text-xs font-semibold text-slate-200 transition hover:border-amber-300/60 hover:text-white"
                        >
                            Back to home
                        </LinkButton>
                    </header>

                    {isLoadingDesktopAppStatus && (
                        <div className="mt-8 flex items-center justify-center gap-3 py-12 text-sm text-slate-400">
                            <Spinner color="yellow" width="w-5" height="h-5" />
                            Checking for updates...
                        </div>
                    )}

                    {!isLoadingDesktopAppStatus && (
                    <div className="mt-7 flex flex-col gap-5">
                        <section className="order-2 rounded-2xl border border-yellow-300/20 bg-linear-to-b from-slate-950/65 to-slate-950/35 p-5 shadow-xl shadow-black/10 sm:p-6">
                            <div className="flex items-start justify-between gap-4">
                                <div>
                                    <h2 className="text-xl font-semibold text-white">Vulcan Studio</h2>
                                </div>
                                <StatusBadge loading={isLoadingDesktopAppStatus} warning={Boolean(appError)} updateAvailable={appOutdated} />
                            </div>

                            <p className={`mt-4 text-sm ${appError ? 'text-red-200' : appOutdated ? 'text-amber-200' : 'text-emerald-200'}`}>
                                {appStatusMessage}
                            </p>
                            <div className="mt-3 flex flex-wrap gap-x-4 gap-y-1 text-xs text-slate-500">
                                <span>Installed: {appCurrent}</span>
                                {appOutdated && <span>Available: {appAvailable}</span>}
                            </div>
                            {appError && <p className="mt-2 text-xs break-words text-red-200">{appError}</p>}

                            {(appOutdated || appInstallProgress.running) && (
                            <button
                                type="button"
                                onClick={() => void installAppUpdate()}
                                disabled={!appOutdated || appInstallProgress.running}
                                className="mt-5 inline-flex w-full cursor-pointer items-center justify-center gap-2 rounded-xl bg-linear-to-r from-yellow-300 to-amber-400 px-5 py-3 text-sm font-bold text-slate-950 shadow-lg shadow-amber-950/20 transition hover:from-yellow-200 hover:to-amber-300 disabled:cursor-not-allowed disabled:from-slate-800 disabled:to-slate-800 disabled:text-slate-400"
                            >
                                {appInstallProgress.running ? (
                                    <Spinner color="white" width="w-4" height="h-4" />
                                ) : appOutdated ? (
                                    <FaCloudDownloadAlt />
                                ) : (
                                    <FaCheckCircle />
                                )}
                                {appInstallProgress.running
                                    ? `Installing app update… ${appInstallProgress.percent}%`
                                    : appOutdated
                                      ? `Update app to ${appAvailable}`
                                      : 'App is up to date'}
                            </button>
                            )}

                            {(appInstallProgress.running || appInstallProgress.logs.length > 0) && (
                                <ProgressLog title="Live app update output" running={appInstallProgress.running} lines={appInstallProgress.logs} />
                            )}
                        </section>
                    </div>
                    )}

                    {setupIsCurrent && (
                        <div className="mt-5 flex flex-col items-center justify-between gap-4 rounded-2xl border border-emerald-400/25 bg-emerald-400/10 px-5 py-4 sm:flex-row">
                            <div className="flex items-center gap-3 text-sm font-semibold text-emerald-200">
                                <FaCheckCircle className="h-5 w-5" /> Everything is ready
                            </div>
                            <LinkButton
                                href="/desktop/"
                                className="inline-flex w-full cursor-pointer items-center justify-center gap-2 rounded-xl bg-linear-to-r from-yellow-300 via-amber-400 to-orange-400 px-5 py-3 text-sm font-bold text-slate-950 transition hover:from-yellow-200 hover:via-amber-300 hover:to-orange-300 sm:w-auto"
                            >
                                Enter Studio <FaArrowRight />
                            </LinkButton>
                        </div>
                    )}

                    </div>
                </div>
            </main>
        </div>
    );
}

function StatusBadge({
    loading,
    warning,
    updateAvailable,
}: {
    loading: boolean;
    warning: boolean;
    updateAvailable: boolean;
}) {
    const label = loading
        ? 'Checking'
        : warning
          ? 'Check unavailable'
            : updateAvailable
              ? 'Update available'
              : 'Up to date';
    const color = warning
        ? 'border-slate-500/40 bg-slate-500/10 text-slate-300'
        : updateAvailable
          ? 'border-amber-400/30 bg-amber-400/10 text-amber-200'
          : 'border-emerald-400/30 bg-emerald-400/10 text-emerald-200';

    return (
        <span className={`shrink-0 rounded-full border px-3 py-1 text-[11px] font-semibold ${color}`}>
            {warning && <FaExclamationTriangle className="mr-1.5 inline" />}
            {label}
        </span>
    );
}

function ProgressLog({ title, running, lines }: { title: string; running: boolean; lines: string[] }) {
    const logEndRef = useRef<HTMLDivElement>(null);

    useEffect(() => {
        if (running) logEndRef.current?.scrollIntoView({ block: 'nearest' });
    }, [lines.length, running]);

    return (
        <div className="mt-4 overflow-hidden rounded-xl border border-amber-200/15 bg-black/35 p-3 shadow-inner">
            <div className="flex items-center justify-between text-[10px] font-semibold tracking-wider text-slate-400 uppercase">
                <span>{title}</span>
                {running && <span className="animate-pulse text-amber-300">Streaming</span>}
            </div>
            <div className="mt-2 max-h-96 min-h-48 space-y-1 overflow-y-auto rounded-lg bg-slate-950/60 p-3 font-mono text-[11px] text-slate-200">
                {lines.length === 0 && <div className="text-slate-500">Waiting for command output...</div>}
                {lines.map((line, index) => (
                    <div key={`${line}-${index}`} className="break-words whitespace-pre-wrap">
                        {line}
                    </div>
                ))}
                <div ref={logEndRef} />
            </div>
        </div>
    );
}
