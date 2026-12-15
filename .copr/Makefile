# Copr's "make srpm" method runs this target in a chroot with network
# access, so the crates are vendored here; the RPM build itself is offline.
# https://docs.pagure.org/copr.copr/user_documentation.html#make-srpm
#
#   make -f .copr/Makefile srpm outdir=DIR [spec=packaging/clipshot.spec]
#
# Installs nothing when the tools are already there, and changes no git
# configuration (safe.directory is set for the one command only).

spec ?= packaging/clipshot.spec
outdir ?= $(CURDIR)
top := $(abspath $(dir $(lastword $(MAKEFILE_LIST)))/..)

srpm:
	@for tool in git cargo rpmbuild xz; do \
	  command -v $$tool >/dev/null || { dnf -y install git cargo rpm-build xz; break; }; \
	done
	set -e; cd "$(top)"; \
	version=$$(sed -n 's/^Version: *//p' "$(spec)"); \
	git -c safe.directory="$(top)" archive --format=tar.gz --prefix=clipshot-$$version/ \
	    -o "$(outdir)/clipshot-$$version.tar.gz" HEAD; \
	work=$$(mktemp -d); \
	cargo vendor --locked --versioned-dirs "$$work/vendor" > /dev/null; \
	tar -C "$$work" -cJf "$(outdir)/clipshot-$$version-vendor.tar.xz" vendor; \
	rm -rf "$$work"; \
	rpmbuild -bs --define "_sourcedir $(outdir)" --define "_srcrpmdir $(outdir)" "$(spec)"

.PHONY: srpm
