local key = KEYS[1]
local mode, expected, value = ARGV[1], ARGV[2], ARGV[3]
if mode == 'create' then
    local ttl = tonumber(ARGV[4])
    local result
    if ttl > 0 then result = redis.call('SET', key, value, 'NX', 'EX', ttl)
    else result = redis.call('SET', key, value, 'NX') end
    if not result then return 'exists' end
    return 'ok'
end
local current = redis.call('TYPE', key).ok
local counts = {string='STRLEN', list='LLEN', hash='HLEN', set='SCARD', zset='ZCARD', stream='XLEN'}
local length = counts[current]
local max = tonumber(ARGV[5])
if not length or redis.call(length, key) > (current == 'string' and max or tonumber(ARGV[6]))
    or redis.call('MEMORY', 'USAGE', key, 'SAMPLES', 0) > max then return 'stale' end
local expires = redis.call('PEXPIRETIME', key)
if expires > 8640000000000000 then return 'stale' end
if redis.sha1hex(redis.call('DUMP', key)) .. ':' .. string.format('%.0f', expires) ~= expected then
    return 'stale'
end
if mode == 'delete' then
    if redis.call('UNLINK', key) ~= 1 then return 'stale' end
elseif mode == 'replace' and current == 'string' then
    if not redis.call('SET', key, value, 'XX', 'KEEPTTL') then return 'stale' end
elseif mode == 'expiry' then
    local ttl = tonumber(ARGV[4])
    if ttl > 0 then
        if redis.call('EXPIRE', key, ttl) ~= 1 then return 'stale' end
    else
        redis.call('PERSIST', key)
    end
elseif mode == 'append' and current == 'stream' then
    local growth = 8192
    for i=7,#ARGV do growth = growth + #ARGV[i] + 128 end
    if redis.call('XLEN', key) >= tonumber(ARGV[6])
        or redis.call('MEMORY', 'USAGE', key, 'SAMPLES', 0) + growth > max then return 'limit' end
    redis.call('XADD', key, '*', unpack(ARGV, 7))
elseif mode == 'entry' and current == 'stream' then
    if redis.call('XDEL', key, value) ~= 1 then return 'stale' end
else
    return 'stale'
end
return 'ok'
