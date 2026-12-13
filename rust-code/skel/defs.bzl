"""skel_test: type-checks .skel specs with //rust-code/skel."""

def _skel_test_impl(ctx):
    script = ctx.actions.declare_file(ctx.label.name + ".sh")
    ctx.actions.write(
        script,
        "#!/bin/sh\nexec {skel} check --no-refs {srcs}\n".format(
            skel = ctx.executable._skel.short_path,
            srcs = " ".join([src.short_path for src in ctx.files.srcs]),
        ),
        is_executable = True,
    )
    runfiles = ctx.runfiles(files = ctx.files.srcs + ctx.files.data + [ctx.executable._skel])
    return [DefaultInfo(executable = script, runfiles = runfiles)]

skel_test = rule(
    implementation = _skel_test_impl,
    test = True,
    attrs = {
        "srcs": attr.label_list(allow_files = [".skel"], mandatory = True),
        "data": attr.label_list(allow_files = [".skel"]),
        "_skel": attr.label(default = "//rust-code/skel", executable = True, cfg = "target"),
    },
)
