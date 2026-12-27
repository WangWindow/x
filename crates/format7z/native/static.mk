# Loaded after the SDK makefile. Archive exactly the objects for this target
# in a stable order so stale files cannot register additional handlers.
.PHONY: format7z-static
format7z-static: $(OBJS)
	$(RM) "$(O)/libformat7z_sdk.a"
	$(AR) crs "$(O)/libformat7z_sdk.a" $(sort $^)
