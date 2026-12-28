-- CRC-32（IEEE 802.3，与 zlib 一致）：初值 0xFFFFFFFF，反射多项式 0xEDB88320，查表法。
-- params.endian 由协议包的字节序设置提供：LE 输出低字节在前，其余按大端输出。
local lookup = {}
for index = 0, 255 do
    local crc = index
    for _ = 1, 8 do
        if crc & 1 ~= 0 then
            crc = (crc >> 1) ~ 0xEDB88320
        else
            crc = crc >> 1
        end
    end
    lookup[index] = crc & 0xFFFFFFFF
end

return function(frame, params)
    local crc = 0xFFFFFFFF
    for index = 1, #frame do
        local slot = (crc ~ string.byte(frame, index)) & 0xFF
        crc = ((crc >> 8) ~ lookup[slot]) & 0xFFFFFFFF
    end
    crc = (crc ~ 0xFFFFFFFF) & 0xFFFFFFFF
    local b1 = (crc >> 24) & 0xFF
    local b2 = (crc >> 16) & 0xFF
    local b3 = (crc >> 8) & 0xFF
    local b4 = crc & 0xFF
    if params.endian == "LE" then
        return string.char(b4, b3, b2, b1)
    end
    return string.char(b1, b2, b3, b4)
end
