import { FaArrowLeft } from 'react-icons/fa';
import { LinkButton } from '@/components/Elements/Link/LinkButton';
import { RobotBatteryStatus } from '@/components/Elements/Robots/RobotBatteryStatus';
import { RobotTemperatureStatus } from '@/components/Elements/Robots/RobotTemperatureStatus';
import { useGetRemoteConfig } from '@/hooks/Control/remote-config.hook';
import { useLanRobotDiscovery } from '@/hooks/Robot/lan-discovery.hook';

export const RobotNavbar = ({ ownedRobot }: { ownedRobot: any }) => {
    const nickname = ownedRobot?.owned_robot?.nickname || ownedRobot?.nickname || '';
    const robotName = nickname || ownedRobot?.robot?.name || 'Robot';
    const { data: remoteConfig } = useGetRemoteConfig(nickname);
    const { data: discoveryResult } = useLanRobotDiscovery(Boolean(nickname));
    const configuredHost = remoteConfig?.remote_ip?.trim() ?? '';
    const discoveredRobot = discoveryResult?.hosts.find((robot) => robot.ipAddress.trim() === configuredHost);

    return (
        <nav className="bg-slate-825 border-slate-725 flex flex-col border-b px-4 py-4 backdrop-blur-sm">
            <div className="flex items-center gap-4">
                <LinkButton
                    href="/desktop/robot"
                    className="inline-flex cursor-pointer items-center gap-2 rounded-lg px-4 py-2 text-sm font-medium text-slate-300 transition-all hover:bg-slate-700/70 hover:text-white"
                >
                    <FaArrowLeft className="h-4 w-4" />
                    Back
                </LinkButton>

                <div className="bg-slate-725 mx-4 h-8 w-0.5" />

                <div className="flex w-full gap-2">
                    <strong className="self-center text-white">{robotName}</strong>
                    <div className="grow"></div>
                    {discoveredRobot ? (
                        <>
                            <RobotTemperatureStatus thermalData={discoveredRobot.thermalData} robotName={robotName} variant="navbar" />
                            <RobotBatteryStatus batteryData={discoveredRobot.batteryData} robotName={robotName} variant="navbar" />
                        </>
                    ) : null}
                </div>
            </div>
        </nav>
    );
};
