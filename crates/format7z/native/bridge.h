#ifndef FORMAT7Z_BRIDGE_H
#define FORMAT7Z_BRIDGE_H

/*
 * This header is the private, fixed-width C ABI boundary of format7z.
 * It intentionally contains no filesystem path and no 7-Zip C++ type.
 */

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct Format7zBridge Format7zBridge;

#define FORMAT7Z_OK 0
#define FORMAT7Z_INVALID_ARGUMENT (-1)
#define FORMAT7Z_CALLBACK_ERROR (-2)
#define FORMAT7Z_PASSWORD_DECLINED (-3)
#define FORMAT7Z_NATIVE_ERROR (-4)
#define FORMAT7Z_STREAM_UNAVAILABLE (-5)

typedef int32_t (*Format7zCreateObjectFn)(const void* class_id,
                                          const void* interface_id,
                                          void**      object);
typedef int32_t (*Format7zGetNumberOfFormatsFn)(uint32_t* number);
typedef int32_t (*Format7zGetHandlerPropertyFn)(uint32_t property_id, void* value);
typedef int32_t (*Format7zGetHandlerProperty2Fn)(uint32_t index, uint32_t property_id, void* value);
typedef int32_t (*Format7zGetNumberOfMethodsFn)(uint32_t* number);
typedef int32_t (*Format7zGetMethodPropertyFn)(uint32_t index, uint32_t property_id, void* value);

typedef struct Format7zBridgeError {
    int32_t status;
    char    message[512];
} Format7zBridgeError;

typedef struct Format7zFormatInfo {
    uint32_t       index;
    uint8_t        class_id[16];
    uint8_t        has_class_id;
    uint32_t       flags;
    uint32_t       time_flags;
    uint32_t       signature_offset;
    uint8_t        update;
    uint8_t        keep_name;
    uint8_t        alt_streams;
    uint8_t        nt_secure;
    const char*    name;
    uint32_t       name_len;
    const char*    extension;
    uint32_t       extension_len;
    const char*    add_extension;
    uint32_t       add_extension_len;
    const uint8_t* signature;
    uint32_t       signature_len;
    const uint8_t* multi_signature;
    uint32_t       multi_signature_len;
} Format7zFormatInfo;

typedef int32_t (*Format7zFormatCallback)(void* user, const Format7zFormatInfo* info);

typedef struct Format7zMethodInfo {
    uint32_t    index;
    uint8_t     id[16];
    uint8_t     has_id;
    uint8_t     decoder[16];
    uint8_t     has_decoder;
    uint8_t     encoder[16];
    uint8_t     has_encoder;
    const char* name;
    uint32_t    name_len;
    const char* description;
    uint32_t    description_len;
    uint8_t     decoder_assigned;
    uint8_t     encoder_assigned;
    uint8_t     is_filter;
} Format7zMethodInfo;

typedef int32_t (*Format7zMethodCallback)(void* user, const Format7zMethodInfo* info);

typedef struct Format7zEntryInfo {
    uint32_t    index;
    const char* path;
    uint32_t    path_len;
    uint8_t     is_dir;
    uint8_t     encrypted;
    uint8_t     link_kind;
    uint8_t     has_size;
    uint8_t     has_pack_size;
    uint8_t     has_mtime;
    uint8_t     has_attrib;
    uint8_t     has_posix_attrib;
    uint8_t     has_crc;
    uint64_t    size;
    uint64_t    pack_size;
    int64_t     mtime_unix_ns;
    uint32_t    attrib;
    uint32_t    posix_attrib;
    uint32_t    crc;
    const char* method;
    uint32_t    method_len;
    const char* link_target;
    uint32_t    link_target_len;
} Format7zEntryInfo;

typedef int32_t (*Format7zEntryCallback)(void* user, const Format7zEntryInfo* info);

typedef int32_t (*Format7zReadCallback)(void*     user,
                                        uint8_t*  data,
                                        uint32_t  size,
                                        uint32_t* processed);
typedef int32_t (*Format7zSeekCallback)(void*     user,
                                        int64_t   offset,
                                        uint32_t  origin,
                                        uint64_t* position);
typedef int32_t (*Format7zWriteCallback)(void*          user,
                                         const uint8_t* data,
                                         uint32_t       size,
                                         uint32_t*      processed);

typedef struct Format7zInputCallbacks {
    void*                user;
    Format7zReadCallback read;
    Format7zSeekCallback seek;
} Format7zInputCallbacks;

typedef struct Format7zOutputCallbacks {
    void*                 user;
    Format7zWriteCallback write;
    Format7zSeekCallback  seek;
} Format7zOutputCallbacks;

typedef int32_t (*Format7zProgressCallback)(void*    user,
                                            uint64_t total,
                                            uint64_t completed,
                                            uint32_t phase);
typedef int32_t (*Format7zPasswordCallback)(void*     user,
                                            uint32_t  reason,
                                            uint32_t  attempt,
                                            uint8_t*  password,
                                            uint32_t  capacity,
                                            uint32_t* length);

typedef void (*Format7zVolumeCloseCallback)(void* user);

typedef struct Format7zVolumeCallbacks {
    void*                       user;
    Format7zReadCallback        read;
    Format7zSeekCallback        seek;
    Format7zVolumeCloseCallback close;
} Format7zVolumeCallbacks;

typedef int32_t (*Format7zOpenVolumeCallback)(void*                    user,
                                              const char*              name,
                                              uint32_t                 name_len,
                                              Format7zVolumeCallbacks* callbacks);

typedef struct Format7zOpenCallbacks {
    void*                      user;
    Format7zProgressCallback   progress;
    Format7zPasswordCallback   password;
    Format7zOpenVolumeCallback volume;
    const char*                archive_name;
    uint32_t                   archive_name_len;
} Format7zOpenCallbacks;

typedef int32_t (*Format7zExtractBeginCallback)(void*                    user,
                                                const Format7zEntryInfo* info,
                                                uint32_t                 ask_mode,
                                                uint32_t*                decision);
typedef int32_t (*Format7zExtractWriteCallback)(void*          user,
                                                const uint8_t* data,
                                                uint32_t       size,
                                                uint32_t*      processed);
typedef int32_t (*Format7zExtractFinishCallback)(void*                    user,
                                                 const Format7zEntryInfo* info,
                                                 int32_t                  operation_result,
                                                 uint64_t                 bytes);

typedef struct Format7zExtractCallbacks {
    void*                         user;
    Format7zProgressCallback      progress;
    Format7zPasswordCallback      password;
    Format7zOpenVolumeCallback    volume;
    const char*                   archive_name;
    uint32_t                      archive_name_len;
    Format7zExtractBeginCallback  begin;
    Format7zExtractWriteCallback  write;
    Format7zExtractFinishCallback finish;
} Format7zExtractCallbacks;

typedef int32_t (*Format7zSourceEntryCallback)(void* user, uint32_t index, Format7zEntryInfo* info);
typedef int32_t (*Format7zSourceReadCallback)(
    void* user, uint32_t index, uint8_t* data, uint32_t size, uint32_t* processed);

typedef struct Format7zSourceCallbacks {
    void*                       user;
    uint32_t                    count;
    Format7zSourceEntryCallback entry;
    Format7zSourceReadCallback  read;
    Format7zProgressCallback    progress;
    Format7zPasswordCallback    password;
} Format7zSourceCallbacks;

typedef struct Format7zThreads {
    uint32_t count;
    uint64_t memory_bytes;
} Format7zThreads;

typedef struct Format7zUpdateOptions {
    const char* method;
    uint32_t    method_len;
    int32_t     level;
    int32_t     solid;
    int32_t     header_encryption;
} Format7zUpdateOptions;

int32_t format7z_bridge_create(Format7zCreateObjectFn        create_object,
                               Format7zGetNumberOfFormatsFn  get_number_of_formats,
                               Format7zGetHandlerPropertyFn  get_handler_property,
                               Format7zGetHandlerProperty2Fn get_handler_property2,
                               Format7zGetNumberOfMethodsFn  get_number_of_methods,
                               Format7zGetMethodPropertyFn   get_method_property,
                               Format7zBridge**              out_bridge,
                               Format7zBridgeError*          out_error);

void format7z_bridge_destroy(Format7zBridge* bridge);

int32_t format7z_bridge_enumerate_formats(Format7zBridge*        bridge,
                                          Format7zFormatCallback callback,
                                          void*                  user,
                                          Format7zBridgeError*   out_error);

int32_t format7z_bridge_enumerate_methods(Format7zBridge*        bridge,
                                          Format7zMethodCallback callback,
                                          void*                  user,
                                          Format7zBridgeError*   out_error);

int32_t format7z_bridge_list(Format7zBridge*               bridge,
                             const uint8_t                 class_id[16],
                             const Format7zInputCallbacks* input,
                             const Format7zOpenCallbacks*  open_callbacks,
                             Format7zEntryCallback         callback,
                             void*                         user,
                             Format7zBridgeError*          out_error);

int32_t format7z_bridge_probe(Format7zBridge*               bridge,
                              const uint8_t                 class_id[16],
                              const Format7zInputCallbacks* input,
                              const Format7zOpenCallbacks*  open_callbacks,
                              Format7zBridgeError*          out_error);

int32_t format7z_bridge_copy_entry(Format7zBridge*                bridge,
                                   const uint8_t                  class_id[16],
                                   Format7zThreads                threads,
                                   const Format7zInputCallbacks*  input,
                                   const Format7zOpenCallbacks*   open_callbacks,
                                   uint32_t                       index,
                                   const Format7zOutputCallbacks* output,
                                   Format7zBridgeError*           out_error);

int32_t format7z_bridge_extract(Format7zBridge*                 bridge,
                                const uint8_t                   class_id[16],
                                Format7zThreads                 threads,
                                const Format7zInputCallbacks*   input,
                                const uint32_t*                 indices,
                                uint32_t                        index_count,
                                int32_t                         test_mode,
                                const Format7zExtractCallbacks* callbacks,
                                Format7zBridgeError*            out_error);

int32_t format7z_bridge_update(Format7zBridge*                bridge,
                               const uint8_t                  class_id[16],
                               Format7zThreads                threads,
                               const Format7zOutputCallbacks* output,
                               const Format7zSourceCallbacks* source,
                               const Format7zUpdateOptions*   options,
                               Format7zBridgeError*           out_error);

#ifdef __cplusplus
}
#endif

#endif
