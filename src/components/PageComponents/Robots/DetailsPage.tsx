'use client';

import Link from 'next/link';
import { Spinner } from '@/components/Elements/Spinner';
import { RemoteConfigSection } from '@/components/PageComponents/Robots/Config/RemoteConfigSection';
import { RobotLayout } from '@/components/PageComponents/Robots/RobotLayout';
import { useSelectedOwnedRobot } from '@/hooks/Models/OwnedRobot/owned-robot.hook';

export const RobotDetailsPage = () => {
    const { data: ownedRobot } = useSelectedOwnedRobot();

    if (!ownedRobot) {
        return (
            <div className="flex h-24 w-full items-center justify-center">
                <Spinner />
            </div>
        );
    }

    return (
        <RobotLayout ownedRobot={ownedRobot}>
            <div className="flex h-full w-full flex-col space-y-4 overflow-y-auto p-4">
                <p className="text-sm text-slate-300">
                    Use Sourccey Kiosk to calibrate the robot and choose shared parts. For live controls,{' '}
                    <Link className="text-amber-300 underline" href="/desktop/">open Studio</Link> and select the robot in Discover.
                </p>
                <RemoteConfigSection ownedRobot={ownedRobot} />
            </div>
        </RobotLayout>
    );
};
