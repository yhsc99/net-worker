-- CRC-16/CCITT-FALSE：初值 0xFFFF，多项式 0x1021，不反射，查表法。
-- params.endian 由协议包的字节序设置提供：LE 输出低字节在前，其余按大端输出。
local lookup = {}
for index = 0, 255 do
    local crc = (index << 8) & 0xFFFF
    for _ = 1, 8 do
        if crc & 0x8000 ~= 0 then
            crc = ((crc << 1) ~ 0x1021) & 0xFFFF
        else
            crc = (crc << 1) & 0xFFFF
        end
    end
    lookup[index] = crc
end

return function(frame, params)
    local crc = 0xFFFF
    for index = 1, #frame do
        local slot = ((crc >> 8) ~ string.byte(frame, index)) & 0xFF
        crc = (((crc << 8) & 0xFFFF) ~ lookup[slot]) & 0xFFFF
    end
    local high = (crc >> 8) & 0xFF
    local low = crc & 0xFF
    if params.endian == "LE" then
        return string.char(low, high)
    end
    return string.char(high, low)
end
