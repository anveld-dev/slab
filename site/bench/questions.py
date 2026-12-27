"""The questions `reads.py` asks: app, recording, clock, path, field, and when."""
ABC = ('abc_130k', 'set_up_the_chess_pieces_on_the_board__9e1bf3fa-e355-492a-a957-d1f3836c5fcc', 'message_log_time'); CAR = ('rerun_example_nuscenes', '7ed9493f86b141e69141dffe442b88dd', 'timestamp')
CASES = {'frame': (*ABC, '/top-camera', 'VideoStream:sample'), 'joint': (*ABC, '/right/arm/state/q', 'Scalars:scalars'), 'sweep': (*CAR, '/world/ego_vehicle/LIDAR_TOP', 'Points3D:positions'),
    'pose': (*CAR, '/world/ego_vehicle', 'Transform3D:translation'), 'gyro': ('bench', '6f7766020b7f4598849aa6acbd5d1ea7', 't', '/sensor_combined/0', 'gyro_rad_0'), 'photo': ('hiw_500', 'Sweep-Floor__episode_2026-05-19_14-35-04__episode_0006', 'message_log_time', '/camera/head/left', 'EncodedImage:blob')}
WHEN = {}
def moment(n): a, r, c, p, f = CASES[n]; return f'{a}\t{r}\t{p}\t{f}\t{c}\t{WHEN.get(n, 2**62)}'
def whole(n): a, r, c, p, f = CASES[n]; return f'{a}\t{r}\t{c}\tgaps\tall\n{-2**63}\t{2**63 - 1}\n\n{p}\t{f}\n'
def jump(n): a, r, c, p, f = CASES[n]; return f'{a}\t{r}\t{p}\t{c}\t{WHEN.get(n, 1756844864914351923)}'
